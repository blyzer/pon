//! Python format-spec mini-language and template-string runtime support.
//!
//! This module intentionally exposes a Rust-internal API.  The baseline codegen
//! still reaches f-strings and t-strings through the existing string helpers;
//! builtin `format`, `str.format`, `str.format_map`, and numeric/string
//! `__format__` implementations should call [`format_object_with_spec`] or
//! [`format_template`] directly from Rust.

use core::ptr;
use std::sync::LazyLock;

use num_bigint::{BigInt, Sign};
use num_traits::{FromPrimitive, Signed, ToPrimitive};

use super::{FStrPartRaw, TStrPartRaw};
use crate::{
	gcroot::HeldRoots,
	intern::{intern, resolve},
	object::{
		PyNumberMethods, PyObject, PyObjectHeader, PyType, PyUnicode, as_object_ptr, is_exact_type,
	},
	thread_state::{pon_err_clear, pon_err_message},
	types::{
		bool_ as bool_type, bytearray_ as bytearray_type, bytes_ as bytes_type, float as float_type,
		int as int_type, str_ as str_type, type_,
	},
};

const TEMPLATE_LITERAL_CONVERSION: u8 = u8::MAX;

#[repr(C)]
struct PyTemplate {
	ob_base:        PyObjectHeader,
	strings:        *mut PyObject,
	interpolations: *mut PyObject,
	values:         *mut PyObject,
}

#[repr(C)]
struct PyInterpolation {
	ob_base:     PyObjectHeader,
	value:       *mut PyObject,
	expression:  *mut PyObject,
	conversion:  *mut PyObject,
	format_spec: *mut PyObject,
}

impl HeldRoots for PyTemplate {
	unsafe fn held_roots(&self, push: &mut dyn FnMut(*mut PyObject)) {
		push(self.strings);
		push(self.interpolations);
		push(self.values);
	}
}

impl HeldRoots for PyInterpolation {
	unsafe fn held_roots(&self, push: &mut dyn FnMut(*mut PyObject)) {
		push(self.value);
		push(self.expression);
		push(self.conversion);
		push(self.format_spec);
	}
}

static TEMPLATE_NUMBER_METHODS: LazyLock<usize> = LazyLock::new(|| {
	let methods = PyNumberMethods { nb_add: Some(template_add), ..PyNumberMethods::EMPTY };
	Box::into_raw(Box::new(methods)) as usize
});

static TEMPLATE_TYPE: LazyLock<usize> = LazyLock::new(|| {
	let mut ty = PyType::new(runtime_type_type(), "Template", core::mem::size_of::<PyTemplate>());
	ty.tp_getattro = Some(template_getattro);
	ty.tp_as_number = *TEMPLATE_NUMBER_METHODS as *mut PyNumberMethods;
	Box::into_raw(Box::new(ty)) as usize
});

static INTERPOLATION_TYPE: LazyLock<usize> = LazyLock::new(|| {
	let mut ty =
		PyType::new(runtime_type_type(), "Interpolation", core::mem::size_of::<PyInterpolation>());
	ty.tp_getattro = Some(interpolation_getattro);
	Box::into_raw(Box::new(ty)) as usize
});

fn runtime_type_type() -> *mut PyType {
	super::with_runtime(|runtime| runtime._type_type).unwrap_or(ptr::null_mut())
}

fn template_type() -> *mut PyType {
	*TEMPLATE_TYPE as *mut PyType
}

fn interpolation_type() -> *mut PyType {
	*INTERPOLATION_TYPE as *mut PyType
}

unsafe extern "C" fn template_getattro(
	object: *mut PyObject,
	name: *mut PyObject,
) -> *mut PyObject {
	let Some(name) = (unsafe { type_::unicode_text(name) }) else {
		return super::return_null_with_error("template attribute name must be str");
	};
	let template = unsafe { &*object.cast::<PyTemplate>() };
	match name {
		"strings" => template.strings,
		"interpolations" => template.interpolations,
		"values" => template.values,
		_ => super::return_null_with_error(format!("attribute '{name}' was not found")),
	}
}

unsafe extern "C" fn interpolation_getattro(
	object: *mut PyObject,
	name: *mut PyObject,
) -> *mut PyObject {
	let Some(name) = (unsafe { type_::unicode_text(name) }) else {
		return super::return_null_with_error("interpolation attribute name must be str");
	};
	let interpolation = unsafe { &*object.cast::<PyInterpolation>() };
	match name {
		"value" => interpolation.value,
		"expression" => interpolation.expression,
		"conversion" => interpolation.conversion,
		"format_spec" => interpolation.format_spec,
		_ => super::return_null_with_error(format!("attribute '{name}' was not found")),
	}
}

unsafe extern "C" fn template_add(left: *mut PyObject, right: *mut PyObject) -> *mut PyObject {
	match unsafe { concat_templates(left, right) } {
		Ok(object) => object,
		Err(message) => super::return_null_with_error(message),
	}
}

/// Formats a Python object using CPython's format-spec mini-language subset for
/// `str`, `int`/`bool`, and `float`, with user-defined `__format__` dispatch
/// for other objects.
pub(crate) fn format_object_with_spec(value: *mut PyObject, spec: &str) -> Result<String, String> {
	// Callers pass raw argv slots; tagged immediates (small ints, tagged
	// floats) must be boxed before the type probes below.
	let value = crate::tag::untag_arg(value);
	if value.is_null() {
		return Err("cannot format NULL object".to_owned());
	}
	if let Err(message) = super::ensure_runtime_initialized() {
		return Err(message);
	}

	// A subclass of `int`, `str` or `float` may define its own `__format__`.
	if unsafe { crate::types::type_::is_payload_subclass_instance(value) }
		&& let Some(text) = unsafe { call_custom_format(value, spec)? }
	{
		return Ok(text);
	}
	if let Some(text) = exact_str(value)? {
		return format_str(&text, spec);
	}
	if let Some(bool_value) = unsafe { bool_type::to_bool(value) } {
		if spec.is_empty() {
			return Ok(if bool_value {
				"True".to_owned()
			} else {
				"False".to_owned()
			});
		}
		return format_int_named(&BigInt::from(i32::from(bool_value)), spec, "bool");
	}
	if let Some(integer) = unsafe { int_type::to_bigint(value) } {
		return format_int(&integer, spec);
	}
	if let Some(float) = unsafe { float_type::to_f64(value) } {
		return format_float(float, spec);
	}
	if !spec.is_empty()
		&& let Some((real, imag)) = unsafe { crate::types::complex_::to_f64s(value) }
	{
		return format_complex(real, imag, spec);
	}

	if let Some(text) = unsafe { call_custom_format(value, spec)? } {
		return Ok(text);
	}

	if spec.is_empty() {
		object_to_str(value)
	} else {
		Err(format!("TypeError: unsupported format string passed to {}.__format__", type_name(value)))
	}
}

/// Raises the error a function of this module returned. Unless it is already
/// raised, or names another type (`TypeError: …`), it is a `ValueError`.
pub(crate) fn raise_format_error(message: &str) -> *mut PyObject {
	if !super::exc::raise_prefixed_diagnostic_text(message) {
		return unsafe { super::exc::pon_raise_value_error(message.as_ptr(), message.len()) };
	}
	ptr::null_mut()
}

/// Formats one f-string or `str.format` replacement value after an optional
/// `!s`, `!r`, or `!a` conversion.
pub(crate) fn format_value_to_text(
	value: *mut PyObject,
	conversion: u8,
	format_spec: *mut PyObject,
) -> Result<String, String> {
	let spec = if format_spec.is_null() {
		None
	} else {
		Some(expect_str(format_spec)?)
	};
	format_value_with_spec_text(value, conversion, spec.as_deref().unwrap_or(""), spec.is_some())
}

fn format_value_with_spec_text(
	value: *mut PyObject,
	conversion: u8,
	spec: &str,
	_has_spec: bool,
) -> Result<String, String> {
	if matches!(conversion, 0 | b's') && super::surrogate::has(value) {
		return Err("unsupported formatting with surrogate strings".to_owned());
	}
	match conversion {
		0 => format_object_with_spec(value, spec),
		b's' => format_str(&object_to_str(value)?, spec),
		b'r' => format_str(&object_to_repr(value)?, spec),
		b'a' => format_str(&str_type::escape_non_ascii(&object_to_repr(value)?), spec),
		_ => Err("unsupported f-string conversion".to_owned()),
	}
}

/// Renders a `str.format`/`str.format_map` template.  `mapping` is used for
/// named fields; positional fields are resolved from `args`.
pub(crate) unsafe fn format_template(
	template: &str,
	args: &[*mut PyObject],
	mapping: Option<*mut PyObject>,
	map_only: bool,
) -> Result<String, String> {
	let numbering = NumberingMode::None;
	let mut state = TemplateFormatState { args, mapping, auto_index: 0, numbering, map_only };
	unsafe { render_template(template, &mut state, MAX_TEMPLATE_DEPTH) }
}

/// Builds a Python 3.14 template-string object from raw codegen parts.
pub(crate) unsafe fn build_template_from_raw(
	parts: *const TStrPartRaw,
	len: usize,
) -> Result<*mut PyObject, String> {
	let parts = raw_template_parts(parts, len)?;
	let _parts_guard = super::scoped_roots(&parts as *const _);
	let mut strings = Vec::new();
	let mut interpolations = Vec::new();
	let mut pending_literal = String::new();

	for part in parts {
		if part.conversion == TEMPLATE_LITERAL_CONVERSION {
			pending_literal.push_str(&expect_str(part.value)?);
			continue;
		}
		if part.value.is_null() {
			pending_literal.push_str(raw_utf8(part.literal, part.literal_len)?);
			continue;
		}
		strings.push(boxed_str(&pending_literal)?);
		pending_literal.clear();
		interpolations.push(boxed_interpolation(part)?);
	}
	strings.push(boxed_str(&pending_literal)?);

	template_from_parts(strings, interpolations)
}

fn format_str(value: &str, spec: &str) -> Result<String, String> {
	let parsed = ParsedFormatSpec::parse(spec, "str")?;
	if !matches!(parsed.ty, None | Some('s')) {
		return Err(parsed.unknown_code("str"));
	}
	let not_allowed = match parsed.sign {
		Some(FormatSign::Space) => Some("Space"),
		Some(_) => Some("Sign"),
		None if parsed.z => Some("Negative zero coercion (z)"),
		None if parsed.alternate => Some("Alternate form (#)"),
		None if parsed.align == Some(FormatAlign::SignAware) => Some("'=' alignment"),
		None => None,
	};
	if let Some(what) = not_allowed {
		return Err(format!("{what} not allowed in string format specifier"));
	}
	let text = if let Some(precision) = parsed.precision {
		truncate_to_precision(value, precision)
	} else {
		value.to_owned()
	};
	Ok(apply_text_width(&text, &parsed, FormatAlign::Left))
}

pub(crate) fn format_int(value: &BigInt, spec: &str) -> Result<String, String> {
	format_int_named(value, spec, "int")
}

pub(crate) fn format_int_named(
	value: &BigInt,
	spec: &str,
	type_name: &str,
) -> Result<String, String> {
	let parsed = ParsedFormatSpec::parse(spec, type_name)?;
	let ty = parsed.ty.unwrap_or('d');
	if matches!(ty, 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') {
		let value = value.to_f64().filter(|value| value.is_finite());
		let value = value.ok_or("OverflowError: int too large to convert to float")?;
		return format_float(value, spec);
	}
	let radix = match ty {
		'd' | 'n' | 'c' => 10,
		'b' => 2,
		'o' => 8,
		'x' | 'X' => 16,
		_ => return Err(parsed.unknown_code(type_name)),
	};
	if parsed.precision.is_some() {
		return Err("Precision not allowed in integer format specifier".to_owned());
	}
	if parsed.z {
		return Err("Negative zero coercion (z) not allowed in integer format specifier".to_owned());
	}
	if ty == 'c' {
		return format_char(value, &parsed);
	}
	let negative = value.sign() == Sign::Minus;
	let mut digits = if radix == 10 {
		crate::types::int::bigint_to_decimal_string(&value.abs())?
	} else {
		value.abs().to_str_radix(radix)
	};
	if ty == 'X' {
		digits.make_ascii_uppercase();
	}
	let prefix = match ty {
		'b' if parsed.alternate => "0b",
		'o' if parsed.alternate => "0o",
		'x' if parsed.alternate => "0x",
		'X' if parsed.alternate => "0X",
		_ => "",
	};
	let sign = sign_text(negative, parsed.sign);
	let group = if radix == 10 { 3 } else { 4 };
	Ok(apply_number_width(sign, prefix, &digits, "", group, &parsed))
}

fn format_char(value: &BigInt, spec: &ParsedFormatSpec) -> Result<String, String> {
	let not_allowed = match spec.sign {
		Some(_) => Some("Sign"),
		None if spec.alternate => Some("Alternate form (#)"),
		None => None,
	};
	if let Some(what) = not_allowed {
		return Err(format!("{what} not allowed with integer format specifier 'c'"));
	}
	let ch = value.to_u32().and_then(char::from_u32);
	let ch = ch.ok_or("OverflowError: %c arg not in range(0x110000)")?;
	Ok(apply_number_width("", "", "", &ch.to_string(), 3, spec))
}

fn format_float(value: f64, spec: &str) -> Result<String, String> {
	let parsed = ParsedFormatSpec::parse(spec, "float")?;
	let ty = parsed.ty.unwrap_or('\0');
	if !matches!(ty, '\0' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'n' | '%') {
		return Err(parsed.unknown_code("float"));
	}
	parsed.check_float_precision()?;

	let suffix = if ty == '%' { "%" } else { "" };
	let (sign, digits, mut rest) = float_parts(value, &parsed, false);
	rest.push_str(suffix);
	Ok(apply_number_width(sign, "", &digits, &rest, 3, &parsed))
}

fn format_complex(real: f64, imag: f64, spec: &str) -> Result<String, String> {
	let parsed = ParsedFormatSpec::parse(spec, "complex")?;
	if !matches!(parsed.ty, None | Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'n')) {
		return Err(parsed.unknown_code("complex"));
	}
	parsed.check_float_precision()?;
	if parsed.fill == '0' {
		return Err("Zero padding is not allowed in complex format specifier".to_owned());
	}
	if parsed.align == Some(FormatAlign::SignAware) {
		return Err("'=' alignment flag is not allowed in complex format specifier".to_owned());
	}
	let part = |value: f64, parsed: &ParsedFormatSpec| {
		let (sign, digits, rest) = float_parts(value, parsed, true);
		let layout = ParsedFormatSpec { width: None, align: None, ..*parsed };
		apply_number_width(sign, "", &digits, &rest, 3, &layout)
	};
	let imag_spec = |sign| ParsedFormatSpec { sign, ..parsed };
	let text = if parsed.ty.is_some() {
		format!("{}{}j", part(real, &parsed), part(imag, &imag_spec(Some(FormatSign::Plus))))
	} else if real == 0.0 && real.is_sign_positive() {
		format!("{}j", part(imag, &parsed))
	} else {
		format!("({}{}j)", part(real, &parsed), part(imag, &imag_spec(Some(FormatSign::Plus))))
	};
	Ok(apply_text_width(&text, &parsed, FormatAlign::Right))
}

/// The sign, the digits before the point and the rest of a formatted float.
/// A part of a complex number has no `.0` when it is whole.
fn float_parts(
	value: f64,
	parsed: &ParsedFormatSpec,
	in_complex: bool,
) -> (&'static str, String, String) {
	let ty = parsed.ty.unwrap_or('\0');
	let precision = parsed.precision.unwrap_or(6);
	let mut negative = value.is_sign_negative() && !value.is_nan();
	let abs = value.abs();
	let body = match ty {
		'\0' => {
			let mut body = match parsed.precision {
				None => {
					let body = float_type::repr_f64(abs);
					match body.strip_suffix(".0") {
						Some(whole) if in_complex => whole.to_owned(),
						_ => body,
					}
				},
				Some(precision) if in_complex => {
					format_float_general(abs, precision, parsed.alternate, false)
				},
				Some(precision) => format_float_default(abs, precision, parsed.alternate),
			};
			if parsed.alternate && abs.is_finite() {
				ensure_float_decimal(&mut body);
			}
			body
		},
		'e' | 'E' => format_float_exp(abs, precision, ty == 'E', parsed.alternate),
		'f' | 'F' => format_float_fixed(abs, precision, ty == 'F', parsed.alternate),
		'g' | 'G' | 'n' => format_float_general(abs, precision, parsed.alternate, ty == 'G'),
		'%' => format_float_fixed(abs * 100.0, precision, false, parsed.alternate),
		_ => unreachable!(),
	};
	if parsed.z && negative && float_body_is_zero(&body) {
		negative = false;
	}
	let sign = sign_text(negative, parsed.sign);
	// Only the digits before the point are zero-padded and grouped.
	let whole = body
		.find(|ch: char| !ch.is_ascii_digit())
		.unwrap_or(body.len());
	let mut rest = body[whole..].to_owned();
	if let Some(separator) = parsed.fraction_grouping
		&& let Some(fraction) = rest.strip_prefix('.')
	{
		let len = fraction
			.find(|ch: char| !ch.is_ascii_digit())
			.unwrap_or(fraction.len());
		let mut grouped = String::from(".");
		for (index, digit) in fraction[..len].char_indices() {
			if index != 0 && index.is_multiple_of(3) {
				grouped.push(separator);
			}
			grouped.push(digit);
		}
		grouped.push_str(&fraction[len..]);
		rest = grouped;
	}
	(sign, body[..whole].to_owned(), rest)
}

/// No float has more digits than this, so any after them are zeros. `format!`
/// panics for a precision above 65535.
const MAX_FLOAT_DIGITS: usize = 1100;

/// `value` with `precision` digits after the point.
fn fixed_digits(value: f64, precision: usize) -> String {
	let shown = precision.min(MAX_FLOAT_DIGITS);
	let mut text = format!("{value:.shown$}");
	text.extend(std::iter::repeat_n('0', precision - shown));
	text
}

/// Like [`fixed_digits`], in scientific notation.
fn exp_digits(value: f64, precision: usize) -> String {
	let shown = precision.min(MAX_FLOAT_DIGITS);
	let mut text = format!("{value:.shown$e}");
	if precision > shown {
		let end = text.find('e').unwrap_or(text.len());
		text.insert_str(end, &"0".repeat(precision - shown));
	}
	text
}

fn format_float_fixed(
	value: f64,
	precision: usize,
	uppercase_special: bool,
	alternate: bool,
) -> String {
	if value.is_nan() {
		return if uppercase_special {
			"NAN".to_owned()
		} else {
			"nan".to_owned()
		};
	}
	if value.is_infinite() {
		return if uppercase_special {
			"INF".to_owned()
		} else {
			"inf".to_owned()
		};
	}
	let mut text = fixed_digits(value, precision);
	if alternate {
		ensure_float_decimal(&mut text);
	}
	text
}

fn format_float_exp(value: f64, precision: usize, uppercase: bool, alternate: bool) -> String {
	if value.is_nan() {
		return if uppercase {
			"NAN".to_owned()
		} else {
			"nan".to_owned()
		};
	}
	if value.is_infinite() {
		return if uppercase {
			"INF".to_owned()
		} else {
			"inf".to_owned()
		};
	}
	let mut text = exp_digits(value, precision);
	if alternate {
		ensure_float_decimal(&mut text);
	}
	normalize_float_exponent(&mut text, 'e');
	if uppercase { text.to_uppercase() } else { text }
}

fn format_float_general(value: f64, precision: usize, alternate: bool, uppercase: bool) -> String {
	if value.is_nan() {
		return if uppercase {
			"NAN".to_owned()
		} else {
			"nan".to_owned()
		};
	}
	if value.is_infinite() {
		return if uppercase {
			"INF".to_owned()
		} else {
			"inf".to_owned()
		};
	}
	// Zeros after the last digit are only kept in the alternate form.
	let max = if alternate {
		usize::MAX
	} else {
		MAX_FLOAT_DIGITS
	};
	let precision = precision.clamp(1, max);
	let exponent = rounded_exponent(value, precision);
	let use_exp = exponent < -4 || exponent >= precision as i32;
	let mut text = if use_exp {
		let frac = precision.saturating_sub(1);
		exp_digits(value, frac)
	} else {
		let frac = (precision as i32 - exponent - 1).max(0) as usize;
		fixed_digits(value, frac)
	};
	if !alternate {
		trim_float_zeros(&mut text);
	} else {
		ensure_float_decimal(&mut text);
	}
	if use_exp {
		normalize_float_exponent(&mut text, 'e');
	}
	if uppercase { text.to_uppercase() } else { text }
}

/// The decimal exponent of `value` once rounded to `precision` digits.
fn rounded_exponent(value: f64, precision: usize) -> i32 {
	let text = format!("{value:.*e}", precision.min(MAX_FLOAT_DIGITS) - 1);
	text
		.split_once('e')
		.and_then(|(_, exponent)| exponent.parse().ok())
		.unwrap_or(0)
}

/// Format type "none" with a precision: like `g`, but it keeps a digit after
/// the point and leaves the plain notation one digit earlier.
fn format_float_default(value: f64, precision: usize, alternate: bool) -> String {
	let digits = precision.max(1);
	if value.is_finite() && rounded_exponent(value, digits) == digits as i32 - 1 {
		let mut text = format_float_exp(value, digits - 1, false, alternate);
		if !alternate {
			trim_float_zeros(&mut text);
		}
		return text;
	}
	let mut text = format_float_general(value, precision, alternate, false);
	if value.is_finite() && !text.contains(['.', 'e']) {
		text.push_str(".0");
	}
	text
}

fn ensure_float_decimal(text: &mut String) {
	let end = text
		.find('e')
		.or_else(|| text.find('E'))
		.unwrap_or(text.len());
	if !text[..end].contains('.') {
		text.insert(end, '.');
	}
}

fn normalize_float_exponent(text: &mut String, marker: char) {
	let Some(exp_pos) = text.find('e').or_else(|| text.find('E')) else {
		return;
	};
	let exponent = &text[exp_pos + 1..];
	let (sign, digits) = if let Some(rest) = exponent.strip_prefix('-') {
		('-', rest)
	} else if let Some(rest) = exponent.strip_prefix('+') {
		('+', rest)
	} else {
		('+', exponent)
	};
	let digits = digits.trim_start_matches('0');
	let digits = if digits.is_empty() { "0" } else { digits };
	let mut normalized = String::with_capacity(4 + digits.len());
	normalized.push(marker);
	normalized.push(sign);
	if digits.len() == 1 {
		normalized.push('0');
	}
	normalized.push_str(digits);
	text.replace_range(exp_pos.., &normalized);
}

fn trim_float_zeros(text: &mut String) {
	let exp = text.find('e');
	let end = exp.unwrap_or(text.len());
	if let Some(dot) = text[..end].find('.') {
		let mut trim_to = end;
		while trim_to > dot + 1 && text.as_bytes()[trim_to - 1] == b'0' {
			trim_to -= 1;
		}
		if trim_to == dot + 1 {
			trim_to = dot;
		}
		text.replace_range(trim_to..end, "");
	}
}

fn float_body_is_zero(body: &str) -> bool {
	let mantissa = body.split(['e', 'E']).next().unwrap_or(body);
	mantissa
		.chars()
		.all(|ch| matches!(ch, '0' | '.' | ',' | '_'))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FormatAlign {
	Left,
	Right,
	Center,
	SignAware,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FormatSign {
	MinusOnly,
	Plus,
	Space,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ParsedFormatSpec {
	fill:              char,
	align:             Option<FormatAlign>,
	sign:              Option<FormatSign>,
	z:                 bool,
	alternate:         bool,
	width:             Option<usize>,
	grouping:          Option<char>,
	precision:         Option<usize>,
	/// Separates the digits after the point.
	fraction_grouping: Option<char>,
	ty:                Option<char>,
}

impl ParsedFormatSpec {
	fn check_float_precision(&self) -> Result<(), String> {
		match self.precision {
			Some(precision) if precision > i32::MAX as usize => Err("precision too big".to_owned()),
			_ => Ok(()),
		}
	}

	fn unknown_code(&self, type_name: &str) -> String {
		match self.ty.unwrap_or('?') {
			ty @ '!'..='\x7f' => {
				format!("Unknown format code '{ty}' for object of type '{type_name}'")
			},
			ty => {
				format!("Unknown format code '\\x{:x}' for object of type '{type_name}'", ty as u32)
			},
		}
	}

	fn parse(spec: &str, type_name: &str) -> Result<Self, String> {
		let mut chars = spec.chars().peekable();
		let mut fill = ' ';
		let mut fill_given = false;
		let mut align = None;
		let mut clone = chars.clone();
		if let (Some(fill_ch), Some(align_ch)) = (clone.next(), clone.next()) {
			if let Some(parsed) = parse_align(align_ch) {
				fill = fill_ch;
				fill_given = true;
				align = Some(parsed);
				chars.next();
				chars.next();
			}
		}
		if align.is_none() {
			if let Some(parsed) = chars.peek().copied().and_then(parse_align) {
				align = Some(parsed);
				chars.next();
			}
		}
		let sign = match chars.peek().copied() {
			Some('+') => {
				chars.next();
				Some(FormatSign::Plus)
			},
			Some('-') => {
				chars.next();
				Some(FormatSign::MinusOnly)
			},
			Some(' ') => {
				chars.next();
				Some(FormatSign::Space)
			},
			_ => None,
		};
		let z = if chars.peek() == Some(&'z') {
			chars.next();
			true
		} else {
			false
		};
		let alternate = if chars.peek() == Some(&'#') {
			chars.next();
			true
		} else {
			false
		};
		// With an explicit fill the 0 is just the width's first digit.
		if !fill_given && chars.peek() == Some(&'0') {
			chars.next();
			fill = '0';
			if align.is_none() && type_name != "str" {
				align = Some(FormatAlign::SignAware);
			}
		}
		let width = parse_digits(&mut chars)?;
		let grouping = parse_grouping(&mut chars)?;
		let mut precision = None;
		let mut fraction_grouping = None;
		if chars.peek() == Some(&'.') {
			chars.next();
			precision = parse_digits(&mut chars)?;
			fraction_grouping = parse_grouping(&mut chars)?;
			if precision.is_none() && fraction_grouping.is_none() {
				return Err("Format specifier missing precision".to_owned());
			}
		}
		let ty = chars.next();
		if chars.next().is_some() {
			return Err(format!("Invalid format specifier '{spec}' for object of type '{type_name}'"));
		}
		if let Some(separator) = fraction_grouping
			&& grouping.is_none()
			&& ty == Some('n')
		{
			return Err(cannot_specify(separator, 'n'));
		}
		if let Some(separator) = grouping {
			let allowed = match ty.unwrap_or('d') {
				'd' | 'e' | 'f' | 'g' | 'E' | 'G' | '%' | 'F' => ty.is_some() || type_name != "str",
				'b' | 'o' | 'x' | 'X' => separator == '_',
				_ => false,
			};
			if !allowed {
				return Err(cannot_specify(separator, ty.unwrap_or('s')));
			}
		}
		Ok(Self {
			fill,
			align,
			sign,
			z,
			alternate,
			width,
			grouping,
			precision,
			fraction_grouping,
			ty,
		})
	}
}

fn cannot_specify(separator: char, ty: char) -> String {
	match ty {
		'!'..='\x7f' => format!("Cannot specify '{separator}' with '{ty}'."),
		_ => format!("Cannot specify '{separator}' with '\\x{:x}'.", ty as u32),
	}
}

fn parse_grouping(
	chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<Option<char>, String> {
	let Some(separator) = chars.next_if(|ch| matches!(ch, ',' | '_')) else {
		return Ok(None);
	};
	match chars.peek() {
		Some(&next) if next == separator => Err(cannot_specify(separator, separator)),
		Some(',' | '_') => Err("Cannot specify both ',' and '_'.".to_owned()),
		_ => Ok(Some(separator)),
	}
}

fn parse_align(ch: char) -> Option<FormatAlign> {
	match ch {
		'<' => Some(FormatAlign::Left),
		'>' => Some(FormatAlign::Right),
		'^' => Some(FormatAlign::Center),
		'=' => Some(FormatAlign::SignAware),
		_ => None,
	}
}

fn parse_digits(
	chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<Option<usize>, String> {
	let mut value = 0usize;
	let mut saw_digit = false;
	while let Some(ch) = chars.peek().copied() {
		if !ch.is_ascii_digit() {
			break;
		}
		saw_digit = true;
		let digit = ch.to_digit(10).expect("ASCII digit") as usize;
		value = value
			.checked_mul(10)
			.and_then(|value| value.checked_add(digit))
			.ok_or_else(|| "Too many decimal digits in format string".to_owned())?;
		chars.next();
	}
	Ok(saw_digit.then_some(value))
}

fn sign_text(negative: bool, sign: Option<FormatSign>) -> &'static str {
	if negative {
		"-"
	} else {
		match sign {
			Some(FormatSign::Plus) => "+",
			Some(FormatSign::Space) => " ",
			Some(FormatSign::MinusOnly) | None => "",
		}
	}
}

/// Lays out a number: `digits` are zero-padded and grouped, `rest` follows.
fn apply_number_width(
	sign: &str,
	prefix: &str,
	digits: &str,
	rest: &str,
	group: usize,
	spec: &ParsedFormatSpec,
) -> String {
	let align = spec.align.unwrap_or(FormatAlign::Right);
	let width = spec.width.unwrap_or(0);
	let other = sign.len() + prefix.len() + str_type::codepoint_len(rest);
	let zeros = spec.fill == '0' && align == FormatAlign::SignAware;
	let digits = match spec.grouping {
		Some(separator) if !digits.is_empty() => {
			let min_width = if zeros {
				width.saturating_sub(other)
			} else {
				0
			};
			group_digits(digits, separator, group, min_width)
		},
		_ => digits.to_owned(),
	};
	let pad = width.saturating_sub(other + digits.len());
	if align == FormatAlign::SignAware {
		let mut out = format!("{sign}{prefix}");
		push_fill(&mut out, spec.fill, pad);
		out.push_str(&digits);
		out.push_str(rest);
		return out;
	}
	apply_text_width(&format!("{sign}{prefix}{digits}{rest}"), spec, FormatAlign::Right)
}

fn apply_text_width(value: &str, spec: &ParsedFormatSpec, default: FormatAlign) -> String {
	let pad = spec
		.width
		.unwrap_or(0)
		.saturating_sub(str_type::codepoint_len(value));
	let left = match spec.align.unwrap_or(default) {
		FormatAlign::Left => 0,
		FormatAlign::Center => pad / 2,
		FormatAlign::Right | FormatAlign::SignAware => pad,
	};
	let mut out = String::with_capacity(value.len() + pad * spec.fill.len_utf8());
	push_fill(&mut out, spec.fill, left);
	out.push_str(value);
	push_fill(&mut out, spec.fill, pad - left);
	out
}

fn push_fill(out: &mut String, fill: char, count: usize) {
	for _ in 0..count {
		out.push(fill);
	}
}

fn truncate_to_precision(value: &str, precision: usize) -> String {
	value.chars().take(precision).collect()
}

/// Puts `separator` between groups of `group` digits, adding zeros in front
/// while the result is shorter than `min_width`.
fn group_digits(digits: &str, separator: char, group: usize, min_width: usize) -> String {
	let mut reversed = String::with_capacity(digits.len() + digits.len() / group);
	let mut left = digits.bytes().rev();
	let mut in_group = 0;
	loop {
		let next = left.next();
		if next.is_none() && reversed.len() >= min_width {
			break;
		}
		if in_group == group {
			reversed.push(separator);
			in_group = 0;
		}
		reversed.push(char::from(next.unwrap_or(b'0')));
		in_group += 1;
	}
	reversed.chars().rev().collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NumberingMode {
	None,
	Auto,
	Manual,
}

struct TemplateFormatState<'a> {
	args:       &'a [*mut PyObject],
	mapping:    Option<*mut PyObject>,
	auto_index: usize,
	numbering:  NumberingMode,
	/// `format_map` has no positional arguments.
	map_only:   bool,
}

/// Levels of `{...}` in a template, the format specs of its fields included.
const MAX_TEMPLATE_DEPTH: usize = 2;

unsafe fn render_template(
	template: &str,
	state: &mut TemplateFormatState<'_>,
	depth: usize,
) -> Result<String, String> {
	if depth == 0 {
		let message = "Max string recursion exceeded";
		super::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::ValueError, message);
		return Err(message.to_owned());
	}
	let mut out = String::new();
	let mut index = 0usize;
	while index < template.len() {
		let rest = &template[index..];
		if rest.starts_with("{{") {
			out.push('{');
			index += 2;
		} else if rest.starts_with("}}") {
			out.push('}');
			index += 2;
		} else if rest.starts_with('{') {
			if rest.len() == 1 {
				return Err("Single '{' encountered in format string".to_owned());
			}
			let (field, len) = split_field(&rest[1..])?;
			out.push_str(&unsafe { render_field(&field, state, depth)? });
			index += 1 + len;
		} else if rest.starts_with('}') {
			return Err("Single '}' encountered in format string".to_owned());
		} else {
			let ch = rest.chars().next().expect("non-empty rest");
			out.push(ch);
			index += ch.len_utf8();
		}
	}
	Ok(out)
}

/// A replacement field, `{name!conversion:spec}`.
struct Field<'a> {
	name:       &'a str,
	conversion: Option<char>,
	spec:       &'a str,
}

unsafe fn render_field(
	field: &Field<'_>,
	state: &mut TemplateFormatState<'_>,
	depth: usize,
) -> Result<String, String> {
	let value = unsafe { resolve_field(field.name, state)? };
	let conversion = match field.conversion {
		None => 0,
		Some(conversion @ ('s' | 'r' | 'a')) => conversion as u8,
		Some(conversion @ '!'..='~') => {
			return Err(format!("Unknown conversion specifier {conversion}"));
		},
		Some(conversion) => {
			return Err(format!("Unknown conversion specifier \\x{:x}", conversion as u32));
		},
	};
	// Only a spec with replacement fields counts as another level.
	let spec = if field.spec.contains('{') {
		unsafe { render_template(field.spec, state, depth - 1)? }
	} else {
		field.spec.to_owned()
	};
	format_value_with_spec_text(value, conversion, &spec, !spec.is_empty())
}

/// Splits the field at the start of `text`, which follows a `{`. Also returns
/// the length up to and including the field's `}`.
fn split_field(text: &str) -> Result<(Field<'_>, usize), String> {
	let mut chars = text.char_indices();
	let mut in_brackets = false;
	let (name_end, end) = loop {
		match chars.next() {
			None => return Err("expected '}' before end of string".to_owned()),
			Some((_, ']')) if in_brackets => in_brackets = false,
			Some(_) if in_brackets => {},
			Some((_, '[')) => in_brackets = true,
			Some((_, '{')) => return Err("unexpected '{' in field name".to_owned()),
			Some((index, ch @ ('}' | ':' | '!'))) => break (index, ch),
			Some(_) => {},
		}
	};
	let name = &text[..name_end];
	let mut conversion = None;
	if end == '}' {
		return Ok((Field { name, conversion, spec: "" }, name_end + 1));
	}
	if end == '!' {
		let Some((_, ch)) = chars.next() else {
			return Err("end of string while looking for conversion specifier".to_owned());
		};
		conversion = Some(ch);
		match chars.next() {
			Some((index, '}')) => return Ok((Field { name, conversion, spec: "" }, index + 1)),
			None | Some((_, ':')) => {},
			Some(_) => return Err("expected ':' after conversion specifier".to_owned()),
		}
	}
	let start = chars.offset();
	let mut nested = 0usize;
	for (index, ch) in chars {
		match ch {
			'{' => nested += 1,
			'}' if nested == 0 => {
				return Ok((Field { name, conversion, spec: &text[start..index] }, index + 1));
			},
			'}' => nested -= 1,
			_ => {},
		}
	}
	Err("unmatched '{' in format spec".to_owned())
}

unsafe fn resolve_field(
	field_name: &str,
	state: &mut TemplateFormatState<'_>,
) -> Result<*mut PyObject, String> {
	let (head, mut rest) = split_field_head(field_name);
	let is_index = head.bytes().all(|byte| byte.is_ascii_digit());
	let mut value = if is_index {
		let index = if head.is_empty() {
			if state.numbering == NumberingMode::Manual {
				return Err(
					"cannot switch from manual field specification to automatic field numbering"
						.to_owned(),
				);
			}
			state.numbering = NumberingMode::Auto;
			state.auto_index += 1;
			state.auto_index - 1
		} else {
			if state.numbering == NumberingMode::Auto {
				return Err(
					"cannot switch from automatic field numbering to manual field specification"
						.to_owned(),
				);
			}
			state.numbering = NumberingMode::Manual;
			head
				.parse::<isize>()
				.map_err(|_| "Too many decimal digits in format string")? as usize
		};
		if state.map_only {
			return Err("Format string contains positional fields".to_owned());
		}
		*state.args.get(index).ok_or_else(|| {
			format!("IndexError: Replacement index {index} out of range for positional args tuple")
		})?
	} else {
		let mapping = state.mapping.ok_or_else(|| format!("KeyError: {head}"))?;
		unsafe { mapping_get(mapping, head)? }
	};

	while !rest.is_empty() {
		if let Some(after_dot) = rest.strip_prefix('.') {
			let len = after_dot.find(['.', '[']).unwrap_or(after_dot.len());
			let attr = &after_dot[..len];
			if attr.is_empty() {
				return Err("Empty attribute in format string".to_owned());
			}
			value = unsafe { attr_get(value, attr)? };
			rest = &after_dot[len..];
		} else if let Some(after_bracket) = rest.strip_prefix('[') {
			let Some(end) = after_bracket.find(']') else {
				return Err("Missing ']' in format string".to_owned());
			};
			let key = &after_bracket[..end];
			if key.is_empty() {
				return Err("Empty attribute in format string".to_owned());
			}
			value = unsafe { item_get(value, key)? };
			rest = &after_bracket[end + 1..];
		} else {
			return Err("Only '.' or '[' may follow ']' in format field specifier".to_owned());
		}
	}
	Ok(value)
}

fn split_field_head(field_name: &str) -> (&str, &str) {
	let index = field_name.find(['.', '[']).unwrap_or(field_name.len());
	(&field_name[..index], &field_name[index..])
}

unsafe fn mapping_get(mapping: *mut PyObject, key: &str) -> Result<*mut PyObject, String> {
	let key = boxed_str(key)?;
	let value = unsafe { super::object::pon_subscript_get(mapping, key, ptr::null_mut()) };
	if value.is_null() {
		// Keep the boxed exception pending: `pon_err_set` preserves it, so a
		// mapping miss stays a catchable `KeyError` (`'{x}'.format()` named
		// fields, `format_map`) instead of degrading to a generic diagnostic.
		let message = pon_err_message().unwrap_or_else(|| "format mapping lookup failed".to_owned());
		Err(message)
	} else {
		Ok(value)
	}
}

unsafe fn attr_get(value: *mut PyObject, attr: &str) -> Result<*mut PyObject, String> {
	let object = unsafe { super::object::pon_get_attr(value, intern(attr), ptr::null_mut()) };
	if object.is_null() {
		// Same convention as `mapping_get`: the boxed AttributeError stays
		// pending and catchable.
		let message =
			pon_err_message().unwrap_or_else(|| format!("attribute '{attr}' was not found"));
		Err(message)
	} else {
		Ok(object)
	}
}

unsafe fn item_get(value: *mut PyObject, key: &str) -> Result<*mut PyObject, String> {
	let key_object = if key.chars().all(|ch| ch.is_ascii_digit()) {
		let index = key
			.parse::<i64>()
			.map_err(|_| "Too many decimal digits in format string")?;
		unsafe { super::pon_const_int(index) }
	} else {
		boxed_str(key)?
	};
	let object = unsafe { super::object::pon_subscript_get(value, key_object, ptr::null_mut()) };
	if object.is_null() {
		// Same convention as `mapping_get`: the boxed IndexError/KeyError
		// stays pending and catchable.
		let message = pon_err_message().unwrap_or_else(|| "format item lookup failed".to_owned());
		Err(message)
	} else {
		Ok(object)
	}
}

unsafe fn call_custom_format(value: *mut PyObject, spec: &str) -> Result<Option<String>, String> {
	let callable =
		unsafe { super::object::pon_get_attr(value, intern("__format__"), ptr::null_mut()) };
	if callable.is_null() {
		pon_err_clear();
		return Ok(None);
	}
	let spec_object = boxed_str(spec)?;
	let mut args = [spec_object];
	let result = unsafe { super::pon_call(callable, args.as_mut_ptr(), args.len()) };
	if result.is_null() {
		let message = pon_err_message().unwrap_or_else(|| "__format__ call failed".to_owned());
		return Err(message);
	}
	match unsafe { crate::types::type_::unicode_text(crate::tag::untag_arg(result)) } {
		_ if super::surrogate::has(result) => {
			Err("unsupported formatting with surrogate strings".to_owned())
		},
		Some(text) => Ok(Some(text.to_owned())),
		None => Err(format!("TypeError: __format__ must return a str, not {}", type_name(result))),
	}
}

unsafe fn concat_templates(
	left: *mut PyObject,
	right: *mut PyObject,
) -> Result<*mut PyObject, String> {
	if !is_template(left) {
		return Err(
			"can only concatenate string.templatelib.Template to string.templatelib.Template"
				.to_owned(),
		);
	}
	if !is_template(right) {
		return Err(format!(
			"can only concatenate string.templatelib.Template (not \"{}\") to \
			 string.templatelib.Template",
			type_name(right)
		));
	}
	let left = unsafe { &*left.cast::<PyTemplate>() };
	let right = unsafe { &*right.cast::<PyTemplate>() };
	let left_strings = tuple_items(left.strings)?;
	let right_strings = tuple_items(right.strings)?;
	let left_interps = tuple_items(left.interpolations)?;
	let right_interps = tuple_items(right.interpolations)?;

	let mut strings = Vec::with_capacity(left_strings.len() + right_strings.len().saturating_sub(1));
	if left_strings.is_empty() || right_strings.is_empty() {
		return Err("template strings tuple is malformed".to_owned());
	}
	strings.extend_from_slice(&left_strings[..left_strings.len() - 1]);
	let merged = format!(
		"{}{}",
		expect_str(left_strings[left_strings.len() - 1])?,
		expect_str(right_strings[0])?
	);
	strings.push(boxed_str(&merged)?);
	strings.extend_from_slice(&right_strings[1..]);

	let mut interpolations = Vec::with_capacity(left_interps.len() + right_interps.len());
	interpolations.extend_from_slice(left_interps);
	interpolations.extend_from_slice(right_interps);
	template_from_parts(strings, interpolations)
}

fn template_from_parts(
	strings: Vec<*mut PyObject>,
	interpolations: Vec<*mut PyObject>,
) -> Result<*mut PyObject, String> {
	let values = interpolations
		.iter()
		.map(|interp| unsafe { (*interp.cast::<PyInterpolation>()).value })
		.collect::<Vec<_>>();
	let strings_tuple = template_tuple(&strings)?;
	let values_tuple = template_tuple(&values)?;
	let interpolations_tuple = template_tuple(&interpolations)?;
	Ok(crate::gcroot::alloc_traced(PyTemplate {
		ob_base:        PyObjectHeader::new(template_type()),
		strings:        strings_tuple,
		values:         values_tuple,
		interpolations: interpolations_tuple,
	}))
}

fn template_tuple(items: &[*mut PyObject]) -> Result<*mut PyObject, String> {
	super::with_runtime(|runtime| super::seq::alloc_tuple_from_slice(runtime, items))
		.unwrap_or_else(|| Err("runtime is not initialized".to_owned()))
}

fn boxed_interpolation(part: &TStrPartRaw) -> Result<*mut PyObject, String> {
	let expression = if part.literal.is_null() && part.expression_interned != 0 {
		let Some(text) = resolve(part.expression_interned) else {
			return Err(format!(
				"template interpolation expression id {} is not interned",
				part.expression_interned
			));
		};
		boxed_str(&text)?
	} else {
		boxed_str(raw_utf8(part.literal, part.literal_len).unwrap_or(""))?
	};
	let conversion = conversion_object(part.conversion)?;
	let format_spec = if part.format_spec.is_null() {
		boxed_str("")?
	} else {
		let _ = expect_str(part.format_spec)?;
		part.format_spec
	};
	Ok(crate::gcroot::alloc_traced(PyInterpolation {
		ob_base: PyObjectHeader::new(interpolation_type()),
		value: part.value,
		expression,
		conversion,
		format_spec,
	}))
}

fn conversion_object(conversion: u8) -> Result<*mut PyObject, String> {
	match conversion {
		0 => {
			let none = unsafe { super::pon_none() };
			if none.is_null() {
				Err("failed to allocate template interpolation conversion".to_owned())
			} else {
				Ok(none)
			}
		},
		b's' => boxed_str("s"),
		b'r' => boxed_str("r"),
		b'a' => boxed_str("a"),
		_ => Err("unsupported template-string conversion".to_owned()),
	}
}

fn boxed_str(text: &str) -> Result<*mut PyObject, String> {
	let object = unsafe { super::pon_const_str(text.as_ptr(), text.len()) };
	if object.is_null() {
		Err("failed to allocate string object".to_owned())
	} else {
		Ok(object)
	}
}

fn expect_str(value: *mut PyObject) -> Result<String, String> {
	exact_str(value)?.ok_or_else(|| format!("expected str, got {}", type_name(value)))
}

fn exact_str(value: *mut PyObject) -> Result<Option<String>, String> {
	if value.is_null() {
		return Ok(None);
	}
	super::with_runtime(|runtime| unsafe {
		if is_exact_type(value, runtime.unicode_type) {
			let unicode = &*value.cast::<PyUnicode>();
			return unicode
				.as_str()
				.map(|text| Some(text.to_owned()))
				.ok_or_else(|| "unicode object contains invalid UTF-8".to_owned());
		}
		Ok(None)
	})
	.unwrap_or_else(|| Err("runtime is not initialized".to_owned()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BytesPercentReceiver {
	Bytes,
	ByteArray,
}

unsafe fn bytes_percent_payload(
	format: *mut PyObject,
) -> Option<(&'static [u8], BytesPercentReceiver)> {
	let object = unsafe { type_::payload_subclass_value(format) }
		.map(crate::tag::untag_arg)
		.unwrap_or(format);
	if object.is_null() || !crate::tag::is_heap(object) {
		return None;
	}
	let ty = unsafe { (*object).ob_type };
	if bytes_type::is_bytes_type(ty) {
		let bytes = unsafe { &*object.cast::<bytes_type::PyBytes>() };
		return Some((unsafe { bytes.as_slice() }, BytesPercentReceiver::Bytes));
	}
	if bytearray_type::is_bytearray_type(ty) {
		let bytearray = unsafe { &*object.cast::<bytearray_type::PyByteArray>() };
		return Some((bytearray.as_slice(), BytesPercentReceiver::ByteArray));
	}
	None
}

pub(crate) unsafe fn bytes_percent_receiver_kind(
	format: *mut PyObject,
) -> Option<BytesPercentReceiver> {
	unsafe { bytes_percent_payload(format).map(|(_, kind)| kind) }
}

fn object_to_str(value: *mut PyObject) -> Result<String, String> {
	if value.is_null() {
		return Err("cannot format NULL object".to_owned());
	}
	if crate::tag::is_small_int(value) {
		return Ok(crate::tag::untag_small_int(value).to_string());
	}
	let ty = unsafe { (*value).ob_type };
	if bytes_type::is_bytes_type(ty) || bytearray_type::is_bytearray_type(ty) {
		return object_to_repr(value);
	}
	super::format_object_for_print(value)
}

fn object_to_repr(value: *mut PyObject) -> Result<String, String> {
	if value.is_null() {
		return Err("cannot repr NULL object".to_owned());
	}
	if crate::tag::is_small_int(value) {
		return Ok(crate::tag::untag_small_int(value).to_string());
	}
	if unsafe { crate::types::type_::is_payload_subclass_instance(value) } {
		// The class may have a `__repr__` of its own.
		return crate::native::builtins_mod::try_repr_text(value)
			.map_err(|()| "repr raised".to_owned());
	}
	let ty = unsafe { (*value).ob_type };
	if bytes_type::is_bytes_type(ty) {
		let bytes = unsafe { &*value.cast::<bytes_type::PyBytes>() };
		return Ok(bytes_type::repr(unsafe { bytes.as_slice() }));
	}
	if bytearray_type::is_bytearray_type(ty) {
		let bytearray = unsafe { &*value.cast::<bytearray_type::PyByteArray>() };
		return Ok(bytearray_type::repr(bytearray.as_slice()));
	}
	if let Some(text) = exact_str(value)? {
		return Ok(str_type::repr_with_bytes(&text, crate::abi::surrogate::raw(value).as_deref()));
	}
	if let Some(value) = unsafe { bool_type::to_bool(value) } {
		return Ok(if value {
			"True".to_owned()
		} else {
			"False".to_owned()
		});
	}
	if let Some(value) = unsafe { int_type::to_bigint(value) } {
		return int_type::bigint_to_decimal_string(&value);
	}
	if let Some(value) = unsafe { float_type::to_f64(value) } {
		return Ok(float_type::repr_f64(value));
	}
	crate::native::builtins_mod::try_repr_text(value).map_err(|()| "repr raised".to_owned())
}

fn type_name(value: *mut PyObject) -> String {
	if value.is_null() {
		return "NULL".to_owned();
	}
	if crate::tag::is_small_int(value) {
		return "int".to_owned();
	}
	unsafe {
		let ty = (*value).ob_type;
		if ty.is_null() {
			"object".to_owned()
		} else {
			(*ty).name().to_owned()
		}
	}
}

fn is_template(value: *mut PyObject) -> bool {
	unsafe { !value.is_null() && (*value).ob_type == template_type().cast_const() }
}

fn tuple_items(object: *mut PyObject) -> Result<&'static [*mut PyObject], String> {
	let Some(items) = (unsafe { super::seq::exact_tuple_slice(object) }) else {
		return Err("expected tuple".to_owned());
	};
	Ok(items)
}

fn raw_bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
	if ptr.is_null() {
		return (len == 0).then_some(&[]);
	}
	Some(unsafe { core::slice::from_raw_parts(ptr, len) })
}

fn raw_utf8<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
	let Some(bytes) = raw_bytes(ptr, len) else {
		return Err("string literal pointer is null".to_owned());
	};
	core::str::from_utf8(bytes).map_err(|_| "string literal is not valid UTF-8".to_owned())
}

fn raw_template_parts<'a>(
	parts: *const TStrPartRaw,
	len: usize,
) -> Result<&'a [TStrPartRaw], String> {
	if parts.is_null() {
		return if len == 0 {
			Ok(&[])
		} else {
			Err("template-string parts pointer is null".to_owned())
		};
	}
	Ok(unsafe { core::slice::from_raw_parts(parts, len) })
}

#[allow(
	dead_code,
	reason = "kept adjacent to TStr raw parsing for future direct f-string raw helpers"
)]
fn raw_fstring_parts<'a>(
	parts: *const FStrPartRaw,
	len: usize,
) -> Result<&'a [FStrPartRaw], String> {
	if parts.is_null() {
		return if len == 0 {
			Ok(&[])
		} else {
			Err("f-string parts pointer is null".to_owned())
		};
	}
	Ok(unsafe { core::slice::from_raw_parts(parts, len) })
}

/// Positional-argument cursor for `%`-formatting, mirroring CPython's
/// `getnextarg` index arithmetic: a tuple carries `(len, 0)`, a single
/// argument carries `(-1, -2)` so it can be consumed exactly once.
struct PercentArgs<'a> {
	args:   *mut PyObject,
	items:  Option<&'a [*mut PyObject]>,
	arglen: isize,
	argidx: isize,
}

impl PercentArgs<'_> {
	fn next(&mut self) -> Result<*mut PyObject, String> {
		if self.argidx < self.arglen {
			let value = match self.items {
				Some(items) => items[self.argidx as usize],
				None => self.args,
			};
			self.argidx += 1;
			Ok(value)
		} else {
			Err("not enough arguments for format string".to_owned())
		}
	}

	fn leftover(&self) -> bool {
		self.argidx < self.arglen
	}
}

/// Mapping-capability probe for `%(key)s` specs and the trailing
/// "not all arguments converted" exemption (CPython `PyMapping_Check`).
fn percent_args_is_mapping(args: *mut PyObject) -> bool {
	if args.is_null() {
		return false;
	}
	if unsafe { crate::types::dict::has_dict_storage(args) } {
		return true;
	}
	let ty = unsafe { (*args).ob_type.cast_mut() };
	if ty.is_null() {
		return false;
	}
	// CPython `PyMapping_Check` is a slot probe: a non-NULL `mp_subscript`
	// makes a mapping (instance-`__dict__` views, the PEP 667 frame-locals
	// proxy).  Heap classes carry `__getitem__` in the type dict instead.
	if unsafe { (*ty).tp_as_mapping.as_ref() }.is_some_and(|methods| methods.mp_subscript.is_some())
	{
		return true;
	}
	unsafe { !crate::descr::lookup_in_type(ty, intern("__getitem__")).is_null() }
}

fn raise_percent_type_error(message: &str) -> *mut PyObject {
	// An operand's `__str__`/`__repr__` may already have raised.
	if super::exc::pending_exception_object().is_some() {
		return core::ptr::null_mut();
	}
	unsafe { super::exc::pon_raise_type_error(message.as_ptr(), message.len()) }
}

fn raise_percent_value_error(message: &str) -> *mut PyObject {
	unsafe { super::exc::pon_raise_value_error(message.as_ptr(), message.len()) }
}

fn raise_percent_overflow_error(message: &str) -> *mut PyObject {
	super::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::OverflowError, message)
}

enum PercentOperandError {
	Message(String),
	Overflow(String),
	Propagated,
}

fn raise_percent_operand_error(error: PercentOperandError) -> *mut PyObject {
	match error {
		PercentOperandError::Message(message) => raise_percent_type_error(&message),
		PercentOperandError::Overflow(message) => raise_percent_overflow_error(&message),
		PercentOperandError::Propagated => ptr::null_mut(),
	}
}

fn pad_percent_bytes(bytes: &[u8], width: Option<usize>, left: bool) -> Vec<u8> {
	let Some(width) = width else {
		return bytes.to_vec();
	};
	if bytes.len() >= width {
		return bytes.to_vec();
	}
	let pad = vec![b' '; width - bytes.len()];
	if left {
		let mut out = Vec::with_capacity(width);
		out.extend_from_slice(bytes);
		out.extend_from_slice(&pad);
		out
	} else {
		let mut out = Vec::with_capacity(width);
		out.extend_from_slice(&pad);
		out.extend_from_slice(bytes);
		out
	}
}

fn percent_bytes_mapping_exempt(args: *mut PyObject) -> bool {
	if type_name(args) == "str" {
		return false;
	}
	if unsafe { bytes_percent_payload(args).is_some() } {
		return false;
	}
	percent_args_is_mapping(args)
}

fn pad_percent_text(text: &str, width: Option<usize>, left: bool) -> String {
	let Some(width) = width else {
		return text.to_owned();
	};
	let count = text.chars().count();
	if count >= width {
		return text.to_owned();
	}
	let pad = " ".repeat(width - count);
	if left {
		format!("{text}{pad}")
	} else {
		format!("{pad}{text}")
	}
}

/// Integer body for `%d`/`%o`/`%x`/`%X`: precision zero-extends the digits,
/// the zero flag pads between sign/prefix and digits (C `printf` rules; the
/// zero flag is ignored once a precision is given).
#[allow(clippy::too_many_arguments)]
fn render_percent_int(
	value: &BigInt,
	radix: u32,
	upper: bool,
	alternate: bool,
	plus: bool,
	space: bool,
	zero: bool,
	left: bool,
	width: Option<usize>,
	precision: Option<usize>,
) -> Result<String, String> {
	let negative = value.sign() == Sign::Minus;
	let mut digits = if radix == 10 {
		crate::types::int::bigint_to_decimal_string(&value.abs())?
	} else {
		value.abs().to_str_radix(radix)
	};
	if upper {
		digits.make_ascii_uppercase();
	}
	if let Some(precision) = precision {
		while digits.len() < precision {
			digits.insert(0, '0');
		}
	}
	let prefix = if alternate {
		match radix {
			8 => "0o",
			16 => {
				if upper {
					"0X"
				} else {
					"0x"
				}
			},
			_ => "",
		}
	} else {
		""
	};
	let sign = if negative {
		"-"
	} else if plus {
		"+"
	} else if space {
		" "
	} else {
		""
	};
	let body_len = sign.len() + prefix.len() + digits.len();
	Ok(match width {
		Some(width) if width > body_len => {
			let pad = width - body_len;
			if left {
				format!("{sign}{prefix}{digits}{}", " ".repeat(pad))
			} else if zero && precision.is_none() {
				format!("{sign}{prefix}{}{digits}", "0".repeat(pad))
			} else {
				format!("{}{sign}{prefix}{digits}", " ".repeat(pad))
			}
		},
		_ => format!("{sign}{prefix}{digits}"),
	})
}

/// `%d`/`%i`/`%u` operand: bool/int directly, float by truncation (CPython
/// routes through `PyNumber_Long`).
unsafe fn percent_int_operand(
	arg: *mut PyObject,
	allow_float: bool,
	ty: char,
) -> Result<BigInt, String> {
	if let Some(value) = unsafe { int_type::to_bigint_including_bool(arg) } {
		return Ok(value);
	}
	if allow_float {
		if unsafe { float_type::is_exact_float(arg) }
			&& let Some(value) = unsafe { float_type::to_f64(arg) }
		{
			return BigInt::from_f64(value.trunc())
				.ok_or_else(|| "cannot convert float infinity or NaN to integer".to_owned());
		}
		match unsafe { percent_long_bigint(arg) } {
			Ok(Some(value)) => return Ok(value),
			Ok(None) => {},
			Err(PercentOperandError::Message(message) | PercentOperandError::Overflow(message)) => {
				return Err(message);
			},
			Err(PercentOperandError::Propagated) => return Err("operand raised".to_owned()),
		}
		return Err(format!("%{ty} format: a real number is required, not {}", type_name(arg)));
	}
	Err(format!("%{ty} format: an integer is required, not {}", type_name(arg)))
}

/// `%e`/`%f`/`%g` operand: float directly, bool/int widened.
unsafe fn percent_float_operand(arg: *mut PyObject) -> Result<f64, String> {
	if let Some(value) = unsafe { float_type::to_f64(arg) } {
		return Ok(value);
	}
	if let Some(value) = unsafe { int_type::to_bigint_including_bool(arg) } {
		return value
			.to_f64()
			.ok_or_else(|| "int too large to convert to float".to_owned());
	}
	Err(format!("must be real number, not {}", type_name(arg)))
}

unsafe fn call_zero_arg_dunder(
	object: *mut PyObject,
	name: &'static str,
) -> Result<Option<*mut PyObject>, PercentOperandError> {
	let method = unsafe { crate::abstract_op::get_attr(object, intern(name)) };
	if method.is_null() {
		if crate::thread_state::pon_err_occurred() {
			pon_err_clear();
		}
		return Ok(None);
	}
	let result = unsafe { super::pon_call(method, ptr::null_mut(), 0) };
	if result.is_null() {
		return Err(PercentOperandError::Propagated);
	}
	Ok(Some(crate::tag::untag_arg(result)))
}

unsafe fn percent_index_bigint(
	arg: *mut PyObject,
	report_bad_result: bool,
) -> Result<Option<BigInt>, PercentOperandError> {
	let ty = unsafe { arg.as_ref().and_then(|object| object.ob_type.as_ref()) };
	if let Some(slot) = ty.and_then(|ty| unsafe {
		ty.tp_as_number
			.as_ref()
			.and_then(|methods| methods.nb_index)
	}) {
		let result = unsafe { slot(arg) };
		if result.is_null() {
			return Err(PercentOperandError::Propagated);
		}
		let result = crate::tag::untag_arg(result);
		if let Some(value) = unsafe { int_type::to_bigint_including_bool(result) } {
			return Ok(Some(value));
		}
		if report_bad_result {
			return Err(PercentOperandError::Message(format!(
				"__index__ returned non-int (type {})",
				type_name(result)
			)));
		}
		return Ok(None);
	}
	if let Some(result) = unsafe { call_zero_arg_dunder(arg, "__index__")? } {
		if let Some(value) = unsafe { int_type::to_bigint_including_bool(result) } {
			return Ok(Some(value));
		}
		if report_bad_result {
			return Err(PercentOperandError::Message(format!(
				"__index__ returned non-int (type {})",
				type_name(result)
			)));
		}
	}
	Ok(None)
}

unsafe fn percent_long_bigint(arg: *mut PyObject) -> Result<Option<BigInt>, PercentOperandError> {
	if let Some(result) = unsafe { call_zero_arg_dunder(arg, "__int__")? } {
		if let Some(value) = unsafe { int_type::to_bigint_including_bool(result) } {
			return Ok(Some(value));
		}
		return Ok(None);
	}
	unsafe { percent_index_bigint(arg, false) }
}

unsafe fn bytes_percent_int_operand(
	arg: *mut PyObject,
	allow_float: bool,
	ty: u8,
) -> Result<BigInt, PercentOperandError> {
	if let Some(value) = unsafe { int_type::to_bigint_including_bool(arg) } {
		return Ok(value);
	}
	if allow_float {
		if unsafe { float_type::is_exact_float(arg) }
			&& let Some(value) = unsafe { float_type::to_f64(arg) }
		{
			return BigInt::from_f64(value.trunc()).ok_or_else(|| {
				PercentOperandError::Message(
					"cannot convert float infinity or NaN to integer".to_owned(),
				)
			});
		}
		if let Some(value) = unsafe { percent_long_bigint(arg)? } {
			return Ok(value);
		}
		return Err(PercentOperandError::Message(format!(
			"%{} format: a real number is required, not {}",
			char::from(ty),
			type_name(arg)
		)));
	}
	if let Some(value) = unsafe { percent_index_bigint(arg, false)? } {
		return Ok(value);
	}
	Err(PercentOperandError::Message(format!(
		"%{} format: an integer is required, not {}",
		char::from(ty),
		type_name(arg)
	)))
}

unsafe fn percent_dunder_bytes(arg: *mut PyObject) -> Result<Option<Vec<u8>>, PercentOperandError> {
	let Some(result) = (unsafe { call_zero_arg_dunder(arg, "__bytes__")? }) else {
		return Ok(None);
	};
	if let Some((bytes, BytesPercentReceiver::Bytes)) = unsafe { bytes_percent_payload(result) } {
		return Ok(Some(bytes.to_vec()));
	}
	Err(PercentOperandError::Message(format!(
		"__bytes__ returned non-bytes (type {})",
		type_name(result)
	)))
}

unsafe fn bytes_percent_bytes_operand(arg: *mut PyObject) -> Result<Vec<u8>, PercentOperandError> {
	if let Ok(bytes) = super::str_::expect_bytes_like(arg) {
		return Ok(bytes);
	}
	if let Some(bytes) = unsafe { percent_dunder_bytes(arg)? } {
		return Ok(bytes);
	}
	Err(PercentOperandError::Message(format!(
		"%b requires a bytes-like object, or an object that implements __bytes__, not '{}'",
		type_name(arg)
	)))
}

unsafe fn bytes_percent_char_operand(arg: *mut PyObject) -> Result<u8, PercentOperandError> {
	if let Some((bytes, kind)) = unsafe { bytes_percent_payload(arg) } {
		if bytes.len() == 1 {
			return Ok(bytes[0]);
		}
		let name = match kind {
			BytesPercentReceiver::Bytes => "bytes",
			BytesPercentReceiver::ByteArray => "bytearray",
		};
		return Err(PercentOperandError::Message(format!(
			"%c requires an integer in range(256) or a single byte, not a {name} object of length {}",
			bytes.len()
		)));
	}
	let value = if let Some(value) = unsafe { int_type::to_bigint_including_bool(arg) } {
		value
	} else if let Some(value) = unsafe { percent_index_bigint(arg, true)? } {
		value
	} else {
		return Err(PercentOperandError::Message(format!(
			"%c requires an integer in range(256) or a single byte, not {}",
			type_name(arg)
		)));
	};
	let Some(value) = value.to_i64() else {
		return Err(PercentOperandError::Overflow("%c arg not in range(256)".to_owned()));
	};
	if !(0..=255).contains(&value) {
		return Err(PercentOperandError::Overflow("%c arg not in range(256)".to_owned()));
	}
	Ok(value as u8)
}

/// CPython `bytes.__mod__` / `bytearray.__mod__` (%-formatting).
///
/// The parser is the byte-oriented sibling of [`percent_format`]: mapping keys
/// are raw bytes, `%b`/`%s` consume bytes-like operands, `%a`/`%r` emit ASCII
/// repr text, and a bytearray receiver produces a bytearray result.
pub(crate) unsafe fn bytes_percent_format(
	format: *mut PyObject,
	args: *mut PyObject,
) -> *mut PyObject {
	let (template, receiver_kind) = match unsafe { bytes_percent_payload(format) } {
		Some(parts) => parts,
		None => return raise_percent_type_error("descriptor '__mod__' requires a 'bytes' object"),
	};
	let items = unsafe { crate::abi::seq::tuple_storage_slice(args) };
	let (arglen, argidx) = match items {
		Some(items) => (items.len() as isize, 0),
		None => (-1, -2),
	};
	let mut state = PercentArgs { args, items, arglen, argidx };
	let arg_is_mapping = items.is_none() && percent_bytes_mapping_exempt(args);

	let mut out = Vec::with_capacity(template.len());
	let mut i = 0usize;
	while i < template.len() {
		let ch = template[i];
		if ch != b'%' {
			out.push(ch);
			i += 1;
			continue;
		}
		i += 1;
		if i >= template.len() {
			return raise_percent_value_error("incomplete format");
		}
		if template[i] == b'%' {
			out.push(b'%');
			i += 1;
			continue;
		}
		let mut key = None;
		if template[i] == b'(' {
			let start = i + 1;
			let mut depth = 1usize;
			let mut j = start;
			while j < template.len() && depth > 0 {
				match template[j] {
					b'(' => depth += 1,
					b')' => depth -= 1,
					_ => {},
				}
				j += 1;
			}
			if depth != 0 {
				return raise_percent_value_error("incomplete format key");
			}
			key = Some(template[start..j - 1].to_vec());
			i = j;
		}
		let mut left = false;
		let mut plus = false;
		let mut space = false;
		let mut alternate = false;
		let mut zero = false;
		loop {
			match template.get(i).copied() {
				Some(b'-') => left = true,
				Some(b'+') => plus = true,
				Some(b' ') => space = true,
				Some(b'#') => alternate = true,
				Some(b'0') => zero = true,
				_ => break,
			}
			i += 1;
		}
		let mut width = None;
		if template.get(i) == Some(&b'*') {
			i += 1;
			let value = match state.next() {
				Ok(value) => value,
				Err(message) => return raise_percent_type_error(&message),
			};
			let Some(value) = (unsafe { int_type::to_bigint_including_bool(value) }) else {
				return raise_percent_type_error("* wants int");
			};
			let Some(value) = value.to_isize() else {
				return raise_percent_value_error("width too big");
			};
			if value < 0 {
				left = true;
			}
			width = Some(value.unsigned_abs());
		} else {
			let mut value = 0usize;
			let mut any = false;
			while let Some(digit) = template
				.get(i)
				.copied()
				.and_then(|ch| ch.is_ascii_digit().then(|| ch - b'0'))
			{
				value = value.saturating_mul(10).saturating_add(digit as usize);
				any = true;
				i += 1;
			}
			if any {
				width = Some(value);
			}
		}
		let mut precision = None;
		if template.get(i) == Some(&b'.') {
			i += 1;
			if template.get(i) == Some(&b'*') {
				i += 1;
				let value = match state.next() {
					Ok(value) => value,
					Err(message) => return raise_percent_type_error(&message),
				};
				let Some(value) = (unsafe { int_type::to_bigint_including_bool(value) }) else {
					return raise_percent_type_error("* wants int");
				};
				let Some(value) = value.to_isize() else {
					return raise_percent_value_error("precision too big");
				};
				precision = Some(value.max(0).unsigned_abs());
			} else {
				let mut value = 0usize;
				while let Some(digit) = template
					.get(i)
					.copied()
					.and_then(|ch| ch.is_ascii_digit().then(|| ch - b'0'))
				{
					value = value.saturating_mul(10).saturating_add(digit as usize);
					i += 1;
				}
				precision = Some(value);
			}
		}
		while matches!(template.get(i), Some(b'h') | Some(b'l') | Some(b'L')) {
			i += 1;
		}
		let Some(&ty) = template.get(i) else {
			return raise_percent_value_error("incomplete format");
		};
		let ty_index = i;
		i += 1;
		let arg = if let Some(key) = key {
			if !arg_is_mapping {
				return raise_percent_type_error("format requires a mapping");
			}
			let key_object = as_object_ptr(bytes_type::boxed_bytes(&key));
			let value = unsafe { super::object::pon_subscript_get(args, key_object, ptr::null_mut()) };
			if value.is_null() {
				return ptr::null_mut();
			}
			value
		} else {
			match state.next() {
				Ok(value) => value,
				Err(message) => return raise_percent_type_error(&message),
			}
		};
		let rendered = match ty {
			b'b' | b's' => {
				let mut bytes = match unsafe { bytes_percent_bytes_operand(arg) } {
					Ok(bytes) => bytes,
					Err(error) => return raise_percent_operand_error(error),
				};
				if let Some(precision) = precision {
					bytes.truncate(precision);
				}
				pad_percent_bytes(&bytes, width, left)
			},
			b'a' | b'r' => {
				let text = match object_to_repr(arg).map(|text| str_type::escape_non_ascii(&text)) {
					Ok(text) => text,
					Err(message) => return raise_percent_type_error(&message),
				};
				let mut bytes = text.into_bytes();
				if let Some(precision) = precision {
					bytes.truncate(precision);
				}
				pad_percent_bytes(&bytes, width, left)
			},
			b'd' | b'i' | b'u' => {
				let value = match unsafe { bytes_percent_int_operand(arg, true, ty) } {
					Ok(value) => value,
					Err(error) => return raise_percent_operand_error(error),
				};
				match render_percent_int(
					&value, 10, false, false, plus, space, zero, left, width, precision,
				) {
					Ok(text) => text.into_bytes(),
					Err(message) => return raise_percent_value_error(&message),
				}
			},
			b'o' | b'x' | b'X' => {
				let value = match unsafe { bytes_percent_int_operand(arg, false, ty) } {
					Ok(value) => value,
					Err(error) => return raise_percent_operand_error(error),
				};
				match render_percent_int(
					&value,
					if ty == b'o' { 8 } else { 16 },
					ty == b'X',
					alternate,
					plus,
					space,
					zero,
					left,
					width,
					precision,
				) {
					Ok(text) => text.into_bytes(),
					Err(message) => return raise_percent_value_error(&message),
				}
			},
			b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => {
				let value = match unsafe { percent_float_operand(arg) } {
					Ok(value) => value,
					Err(message) => return raise_percent_type_error(&message),
				};
				let ty = char::from(ty);
				let sign = if plus {
					"+"
				} else if space {
					" "
				} else {
					""
				};
				let hash = if alternate { "#" } else { "" };
				let prec = precision.unwrap_or(6);
				let spec = match width {
					Some(w) if left => format!("<{sign}{hash}{w}.{prec}{ty}"),
					Some(w) if zero => format!("{sign}{hash}0{w}.{prec}{ty}"),
					Some(w) => format!("{sign}{hash}{w}.{prec}{ty}"),
					None => format!("{sign}{hash}.{prec}{ty}"),
				};
				match format_float(value, &spec) {
					Ok(text) => text.into_bytes(),
					Err(message) => return raise_percent_value_error(&message),
				}
			},
			b'c' => match unsafe { bytes_percent_char_operand(arg) } {
				Ok(byte) => pad_percent_bytes(&[byte], width, left),
				Err(error) => return raise_percent_operand_error(error),
			},
			other if other <= 0x7f => {
				let other = char::from(other);
				return raise_percent_value_error(&format!(
					"unsupported format character '{other}' (0x{:x}) at index {ty_index}",
					other as u32
				));
			},
			_ => return raise_percent_overflow_error("character argument not in range(0x110000)"),
		};
		out.extend_from_slice(&rendered);
	}
	if !arg_is_mapping && state.leftover() {
		return raise_percent_type_error("not all arguments converted during bytes formatting");
	}
	match receiver_kind {
		BytesPercentReceiver::Bytes => as_object_ptr(bytes_type::boxed_bytes(&out)),
		BytesPercentReceiver::ByteArray => as_object_ptr(bytearray_type::boxed_bytearray(&out)),
	}
}

/// CPython `str.__mod__` (%-formatting): renders `format % args`.  Raises the
/// matching Python exception and returns NULL on failure; mapping-key lookups
/// propagate their own exceptions (`KeyError`).
pub(crate) unsafe fn percent_format(format: *mut PyObject, args: *mut PyObject) -> *mut PyObject {
	let template = match exact_str(format) {
		Ok(Some(template)) => template,
		Ok(None) => return raise_percent_type_error("descriptor '__mod__' requires a 'str' object"),
		Err(message) => return raise_percent_type_error(&message),
	};
	// CPython `PyTuple_Check`: tuple SUBCLASS operands (namedtuple) spread as
	// individual args too; the storage view covers both tuple layouts.
	let items = unsafe { crate::abi::seq::tuple_storage_slice(args) };
	if super::surrogate::has(format)
		|| super::surrogate::has(args)
		|| items.is_some_and(|items| items.iter().copied().any(super::surrogate::has))
	{
		if template == "%s" && super::surrogate::has(args) {
			return args;
		}
		return raise_percent_value_error("unsupported percent formatting with surrogate strings");
	}
	let (arglen, argidx) = match items {
		Some(items) => (items.len() as isize, 0),
		None => (-1, -2),
	};
	let mut state = PercentArgs { args, items, arglen, argidx };
	let arg_is_mapping =
		items.is_none() && type_name(args) != "str" && percent_args_is_mapping(args);

	let chars: Vec<char> = template.chars().collect();
	let mut out = String::with_capacity(template.len());
	let mut i = 0usize;
	while i < chars.len() {
		let ch = chars[i];
		if ch != '%' {
			out.push(ch);
			i += 1;
			continue;
		}
		i += 1;
		if i >= chars.len() {
			return raise_percent_value_error("incomplete format");
		}
		// Optional parenthesized mapping key, with nesting (CPython parity).
		let mut key = None;
		if chars[i] == '(' {
			let start = i + 1;
			let mut depth = 1usize;
			let mut j = start;
			while j < chars.len() && depth > 0 {
				match chars[j] {
					'(' => depth += 1,
					')' => depth -= 1,
					_ => {},
				}
				j += 1;
			}
			if depth != 0 {
				return raise_percent_value_error("incomplete format key");
			}
			key = Some(chars[start..j - 1].iter().collect::<String>());
			i = j;
		}
		let mut left = false;
		let mut plus = false;
		let mut space = false;
		let mut alternate = false;
		let mut zero = false;
		loop {
			match chars.get(i) {
				Some('-') => left = true,
				Some('+') => plus = true,
				Some(' ') => space = true,
				Some('#') => alternate = true,
				Some('0') => zero = true,
				_ => break,
			}
			i += 1;
		}
		let mut width = None;
		if chars.get(i) == Some(&'*') {
			i += 1;
			let value = match state.next() {
				Ok(value) => value,
				Err(message) => return raise_percent_type_error(&message),
			};
			let Some(value) = (unsafe { int_type::to_bigint_including_bool(value) }) else {
				return raise_percent_type_error("* wants int");
			};
			let Some(value) = value.to_isize() else {
				return raise_percent_value_error("width too big");
			};
			if value < 0 {
				left = true;
				width = Some(value.unsigned_abs());
			} else {
				width = Some(value.unsigned_abs());
			}
		} else {
			let mut value = 0usize;
			let mut any = false;
			while let Some(digit) = chars.get(i).and_then(|ch| ch.to_digit(10)) {
				value = value.saturating_mul(10).saturating_add(digit as usize);
				any = true;
				i += 1;
			}
			if any {
				width = Some(value);
			}
		}
		let mut precision = None;
		if chars.get(i) == Some(&'.') {
			i += 1;
			if chars.get(i) == Some(&'*') {
				i += 1;
				let value = match state.next() {
					Ok(value) => value,
					Err(message) => return raise_percent_type_error(&message),
				};
				let Some(value) = (unsafe { int_type::to_bigint_including_bool(value) }) else {
					return raise_percent_type_error("* wants int");
				};
				let Some(value) = value.to_isize() else {
					return raise_percent_value_error("precision too big");
				};
				precision = Some(value.max(0).unsigned_abs());
			} else {
				let mut value = 0usize;
				while let Some(digit) = chars.get(i).and_then(|ch| ch.to_digit(10)) {
					value = value.saturating_mul(10).saturating_add(digit as usize);
					i += 1;
				}
				precision = Some(value);
			}
		}
		while matches!(chars.get(i), Some('h') | Some('l') | Some('L')) {
			i += 1;
		}
		let Some(&ty) = chars.get(i) else {
			return raise_percent_value_error("incomplete format");
		};
		let ty_index = i;
		i += 1;
		if ty == '%' {
			out.push('%');
			continue;
		}
		let arg = if let Some(key) = key {
			if !arg_is_mapping {
				return raise_percent_type_error("format requires a mapping");
			}
			let key_object = match boxed_str(&key) {
				Ok(object) => object,
				Err(message) => return raise_percent_type_error(&message),
			};
			let value = unsafe { super::object::pon_subscript_get(args, key_object, ptr::null_mut()) };
			if value.is_null() {
				return ptr::null_mut();
			}
			value
		} else {
			match state.next() {
				Ok(value) => value,
				Err(message) => return raise_percent_type_error(&message),
			}
		};
		let rendered = match ty {
			's' | 'r' | 'a' => {
				let text = match ty {
					's' => object_to_str(arg),
					'r' => object_to_repr(arg),
					_ => object_to_repr(arg).map(|text| str_type::escape_non_ascii(&text)),
				};
				let text = match text {
					Ok(text) => text,
					Err(message) => return raise_percent_type_error(&message),
				};
				let text = match precision {
					Some(precision) => truncate_to_precision(&text, precision),
					None => text,
				};
				pad_percent_text(&text, width, left)
			},
			'd' | 'i' | 'u' => {
				let value = match unsafe { percent_int_operand(arg, true, ty) } {
					Ok(value) => value,
					Err(message) => return raise_percent_type_error(&message),
				};
				match render_percent_int(
					&value, 10, false, false, plus, space, zero, left, width, precision,
				) {
					Ok(text) => text,
					Err(message) => return raise_percent_value_error(&message),
				}
			},
			'o' | 'x' | 'X' => {
				let value = match unsafe { percent_int_operand(arg, false, ty) } {
					Ok(value) => value,
					Err(message) => return raise_percent_type_error(&message),
				};
				match render_percent_int(
					&value,
					if ty == 'o' { 8 } else { 16 },
					ty == 'X',
					alternate,
					plus,
					space,
					zero,
					left,
					width,
					precision,
				) {
					Ok(text) => text,
					Err(message) => return raise_percent_value_error(&message),
				}
			},
			'e' | 'E' | 'f' | 'F' | 'g' | 'G' => {
				let value = match unsafe { percent_float_operand(arg) } {
					Ok(value) => value,
					Err(message) => return raise_percent_type_error(&message),
				};
				let sign = if plus {
					"+"
				} else if space {
					" "
				} else {
					""
				};
				let hash = if alternate { "#" } else { "" };
				let prec = precision.unwrap_or(6);
				let spec = match width {
					Some(w) if left => format!("<{sign}{hash}{w}.{prec}{ty}"),
					Some(w) if zero => format!("{sign}{hash}0{w}.{prec}{ty}"),
					Some(w) => format!("{sign}{hash}{w}.{prec}{ty}"),
					None => format!("{sign}{hash}.{prec}{ty}"),
				};
				match format_float(value, &spec) {
					Ok(text) => text,
					Err(message) => return raise_percent_value_error(&message),
				}
			},
			'c' => {
				let text = match exact_str(arg) {
					Ok(text) => text,
					Err(message) => return raise_percent_type_error(&message),
				};
				if let Some(text) = text {
					if text.chars().count() != 1 {
						return raise_percent_type_error(
							"%c requires an int or a unicode character, not str",
						);
					}
					pad_percent_text(&text, width, left)
				} else if let Some(value) = unsafe { int_type::to_bigint_including_bool(arg) } {
					let Some(ch) = value.to_u32().and_then(char::from_u32) else {
						return raise_percent_value_error("%c arg not in range(0x110000)");
					};
					pad_percent_text(&ch.to_string(), width, left)
				} else {
					return raise_percent_type_error(&format!(
						"%c requires an int or a unicode character, not {}",
						type_name(arg)
					));
				}
			},
			other => {
				return raise_percent_value_error(&format!(
					"unsupported format character '{other}' (0x{:x}) at index {ty_index}",
					other as u32
				));
			},
		};
		out.push_str(&rendered);
	}
	if !arg_is_mapping && state.leftover() {
		return raise_percent_type_error("not all arguments converted during string formatting");
	}
	match boxed_str(&out) {
		Ok(object) => object,
		Err(message) => raise_percent_type_error(&message),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::thread_state::test_state_lock;

	fn init() -> std::sync::MutexGuard<'static, ()> {
		let guard = test_state_lock();
		unsafe {
			assert_eq!(super::super::pon_runtime_init(), 0);
		}
		guard
	}

	fn bytes_object(bytes: &[u8]) -> *mut PyObject {
		as_object_ptr(bytes_type::boxed_bytes(bytes))
	}

	fn bytearray_object(bytes: &[u8]) -> *mut PyObject {
		as_object_ptr(bytearray_type::boxed_bytearray(bytes))
	}

	unsafe fn empty_tuple() -> *mut PyObject {
		unsafe { super::super::seq::pon_build_tuple(core::ptr::null_mut(), 0) }
	}

	unsafe fn tuple_from(items: &mut [*mut PyObject]) -> *mut PyObject {
		unsafe { super::super::seq::pon_build_tuple(items.as_mut_ptr(), items.len()) }
	}

	unsafe fn bytes_result(object: *mut PyObject) -> Vec<u8> {
		let Some((bytes, BytesPercentReceiver::Bytes)) = (unsafe { bytes_percent_payload(object) })
		else {
			panic!("expected bytes result");
		};
		bytes.to_vec()
	}

	unsafe fn bytearray_result(object: *mut PyObject) -> Vec<u8> {
		let Some((bytes, BytesPercentReceiver::ByteArray)) =
			(unsafe { bytes_percent_payload(object) })
		else {
			panic!("expected bytearray result");
		};
		bytes.to_vec()
	}

	#[test]
	fn bytes_percent_handles_empty_format_literals_and_bytearray_result() {
		let _guard = init();
		unsafe {
			let args = empty_tuple();
			assert_eq!(bytes_result(bytes_percent_format(bytes_object(b""), args)), b"");
			assert_eq!(bytes_result(bytes_percent_format(bytes_object(b"%%"), args)), b"%");
			assert_eq!(
				bytearray_result(bytes_percent_format(
					bytearray_object(b"%c"),
					super::super::pon_const_int(65)
				)),
				b"A"
			);
		}
	}

	#[test]
	fn bytes_percent_formats_b_and_s_bytes_operands() {
		let _guard = init();
		unsafe {
			let mut args = [bytes_object(b"alpha"), bytearray_object(b"beta")];
			let args = tuple_from(&mut args);
			let result = bytes_percent_format(bytes_object(b"%b:%s"), args);
			assert_eq!(bytes_result(result), b"alpha:beta");
		}
	}

	#[test]
	fn bytes_percent_mapping_uses_bytes_keys() {
		let _guard = init();
		unsafe {
			let mut pairs = [bytes_object(b"name"), bytes_object(b"pon")];
			let mapping = super::super::map::pon_build_map(pairs.as_mut_ptr(), 1);
			let result = bytes_percent_format(bytes_object(b"%(name)b"), mapping);
			assert_eq!(bytes_result(result), b"pon");
		}
	}

	#[test]
	fn formats_integer_bases_grouping_and_sign_aware_zero() {
		let _guard = init();
		unsafe {
			let value = super::super::pon_const_int(-255);
			assert_eq!(format_object_with_spec(value, "#08x").unwrap(), "-0x000ff");
			assert_eq!(format_object_with_spec(value, "+,d").unwrap(), "-255");
			let big = int_type::from_bigint(BigInt::from(65_535));
			assert_eq!(format_object_with_spec(big, "#_x").unwrap(), "0xffff");
		}
	}

	#[test]
	fn formats_float_percent_z_and_general() {
		let _guard = init();
		let value = float_type::from_f64(-0.00001);
		assert_eq!(format_object_with_spec(value, "z.1f").unwrap(), "0.0");
		assert_eq!(format_object_with_spec(float_type::from_f64(0.125), ".1%").unwrap(), "12.5%");
		assert_eq!(
			format_object_with_spec(float_type::from_f64(12345.0), ",.2f").unwrap(),
			"12,345.00"
		);
	}

	#[test]
	fn formats_text_alignment_and_precision() {
		let _guard = init();
		let value = boxed_str("héllo").unwrap();
		assert_eq!(format_object_with_spec(value, ".3s").unwrap(), "hél");
		assert_eq!(format_object_with_spec(value, "*^7").unwrap(), "*héllo*");
	}

	#[test]
	fn template_renderer_resolves_auto_manual_attrs_and_items() {
		let _guard = init();
		unsafe {
			let first = boxed_str("alpha").unwrap();
			let second = super::super::pon_const_int(42);
			let args = [first, second];
			assert_eq!(
				format_template("{0} {1:#x} {{ok}}", &args, None, false).unwrap(),
				"alpha 0x2a {ok}"
			);
		}
	}
}
