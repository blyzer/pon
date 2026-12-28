//! Float numeric tower implementation.

use core::{ffi::c_int, ptr};
use std::sync::LazyLock;

use num_bigint::BigInt;

use crate::{
	abstract_op::{
		BINARY_ADD, BINARY_DIV, BINARY_FLOORDIV, BINARY_MOD, BINARY_MUL, BINARY_POW, BINARY_SUB,
		RICH_EQ, RICH_GE, RICH_GT, RICH_LE, RICH_LT, RICH_NE,
	},
	object::{PyNumberMethods, PyObject, PyObjectHeader, PyType},
};

#[repr(C)]
#[derive(Debug)]
pub struct PyFloat {
	/// Common object header; this field must remain first.
	pub ob_base: PyObjectHeader,
	/// IEEE-754 double payload.
	pub value:   f64,
}

static FLOAT_NUMBER_METHODS: LazyLock<usize> =
	LazyLock::new(|| Box::into_raw(Box::new(make_number_methods())) as usize);
static FLOAT_TYPE: LazyLock<usize> = LazyLock::new(|| {
	let mut ty = PyType::new(ptr::null(), "float", core::mem::size_of::<PyFloat>());
	ty.tp_hash = Some(hash_slot);
	ty.tp_bool = Some(bool_slot);
	ty.tp_as_number = number_methods_ptr();
	Box::into_raw(Box::new(ty)) as usize
});

/// Returns the process-wide `float` type object (C-API twin registration).
#[must_use]
pub fn float_type() -> *mut PyType {
	*FLOAT_TYPE as *mut PyType
}

/// Boxes an IEEE-754 double as a Python `float`.
#[must_use]
pub fn from_f64(value: f64) -> *mut PyObject {
	crate::abi::alloc_float(PyFloat {
		ob_base: PyObjectHeader::new(*FLOAT_TYPE as *const PyType),
		value,
	})
}

/// Returns true for exact `float` objects.
#[must_use]
pub unsafe fn is_exact_float(object: *mut PyObject) -> bool {
	!object.is_null()
		&& crate::tag::is_heap(object)
		&& unsafe { (*object).ob_type == float_type().cast_const() }
}

/// The value of a `float` or of an instance of a class derived from it.
#[must_use]
pub unsafe fn to_f64(object: *mut PyObject) -> Option<f64> {
	let value = if unsafe { is_exact_float(object) } {
		object
	} else {
		unsafe { crate::types::type_::payload_subclass_value(object) }
			.filter(|&value| unsafe { is_exact_float(value) })?
	};
	Some(unsafe { (*value.cast::<PyFloat>()).value })
}

/// Formats an `f64` using CPython's `repr(float)` rules.
///
/// CPython prints the shortest decimal string that round-trips to the same
/// double, choosing fixed notation for `-4 < decpt <= 16` and scientific
/// notation otherwise, where `decpt` is the position of the decimal point
/// relative to the significant digits. Rust's `{:e}` supplies the same shortest
/// round-trip digits; this function only applies CPython's placement and
/// exponent-padding rules so `print(x)` and `repr(x)` match the reference
/// interpreter (e.g. `2.0`, `-0.0`, `1e-05`, `1e+16`, `nan`, `inf`).
#[must_use]
pub fn repr_f64(value: f64) -> String {
	if value.is_nan() {
		return "nan".to_owned();
	}
	if value.is_infinite() {
		return if value < 0.0 {
			"-inf".to_owned()
		} else {
			"inf".to_owned()
		};
	}

	let negative = value.is_sign_negative();
	let mut formatted = format!("{:e}", value.abs());
	// Two shortest forms of 16 or 17 digits can be equally close to a value. Of
	// these Python takes the one that ends in an even digit.
	let len = formatted.bytes().take_while(|&byte| byte != b'e').count();
	if len > 16 {
		let nearest = format!("{:.*e}", len - 2, value.abs());
		if nearest.parse() == Ok(value.abs()) {
			formatted = nearest;
		}
	}
	let (mantissa, exp) = formatted
		.split_once('e')
		.expect("{:e} always emits an exponent");
	let exp: i32 = exp.parse().expect("{:e} exponent is a valid integer");
	let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
	let body = place_decimal(&digits, exp + 1);
	if negative { format!("-{body}") } else { body }
}

/// The value of a `float` argument: surrounded by whitespace, in the decimal
/// digits of any script, with single underscores between digits.
pub(crate) fn parse(text: &str) -> Option<f64> {
	// Unlike `str.isspace()`, this leaves out the separators \x1c to \x1f.
	let text = text.trim();
	let mut ascii = String::with_capacity(text.len());
	let mut chars = text.chars().peekable();
	while let Some(ch) = chars.next() {
		if let Some(digit) = crate::native::decimal_digit_value(ch) {
			ascii.push(char::from_digit(digit, 10)?);
		} else if ch == '_' {
			let after_digit = ascii.ends_with(|ch: char| ch.is_ascii_digit());
			let next = chars.peek().copied();
			if !after_digit || next.and_then(crate::native::decimal_digit_value).is_none() {
				return None;
			}
		} else {
			ascii.push(ch);
		}
	}
	ascii.parse().ok()
}

/// Places the decimal point (or renders scientific notation) for shortest
/// round-trip `digits` whose decimal point sits after `decpt` significant
/// digits.
fn place_decimal(digits: &str, decpt: i32) -> String {
	let len = digits.len() as i32;
	if decpt <= -4 || decpt > 16 {
		let sci_exp = decpt - 1;
		let mut out = String::with_capacity(digits.len() + 5);
		out.push_str(&digits[..1]);
		if digits.len() > 1 {
			out.push('.');
			out.push_str(&digits[1..]);
		}
		out.push('e');
		out.push(if sci_exp < 0 { '-' } else { '+' });
		out.push_str(&format!("{:02}", sci_exp.unsigned_abs()));
		out
	} else if decpt <= 0 {
		format!("0.{}{}", "0".repeat((-decpt) as usize), digits)
	} else if decpt >= len {
		format!("{}{}.0", digits, "0".repeat((decpt - len) as usize))
	} else {
		let split = decpt as usize;
		format!("{}.{}", &digits[..split], &digits[split..])
	}
}

/// CPython-compatible numeric hash for finite floats and infinities.
#[must_use]
pub fn hash_f64(value: f64) -> isize {
	const HASH_BITS: i32 = 61;
	const HASH_MODULUS: u128 = (1_u128 << HASH_BITS) - 1;
	const HASH_INF: isize = 314_159;

	if value == 0.0 {
		return 0;
	}
	if value.is_nan() {
		let hash = value.to_bits() as isize;
		return if hash == -1 { -2 } else { hash };
	}
	if value.is_infinite() {
		return if value.is_sign_negative() {
			-HASH_INF
		} else {
			HASH_INF
		};
	}

	let bits = value.to_bits();
	let negative = bits >> 63 != 0;
	let exp_bits = ((bits >> 52) & 0x7ff) as i32;
	let frac = bits & ((1_u64 << 52) - 1);
	let (mut mantissa, mut exponent) = if exp_bits == 0 {
		(frac, 1 - 1023 - 52)
	} else {
		((1_u64 << 52) | frac, exp_bits - 1023 - 52)
	};
	while exponent < 0 && mantissa & 1 == 0 {
		mantissa >>= 1;
		exponent += 1;
	}

	let mut hash = (u128::from(mantissa) % HASH_MODULUS) as i128;
	if exponent >= 0 {
		hash = (hash * pow2_mod(exponent as u32) as i128) % HASH_MODULUS as i128;
	} else {
		let denom_power = (-exponent) % HASH_BITS;
		let inverse_power = if denom_power == 0 {
			0
		} else {
			HASH_BITS - denom_power
		};
		hash = (hash * pow2_mod(inverse_power as u32) as i128) % HASH_MODULUS as i128;
	}
	if negative {
		hash = -hash;
	}
	if hash == -1 { -2 } else { hash as isize }
}

fn pow2_mod(exponent: u32) -> u128 {
	const HASH_BITS: u32 = 61;
	const HASH_MODULUS: u128 = (1_u128 << HASH_BITS) - 1;
	let shift = exponent % HASH_BITS;
	if shift == 0 {
		1
	} else {
		(1_u128 << shift) % HASH_MODULUS
	}
}

/// Returns the float protocol slot table.
#[must_use]
pub fn number_methods_ptr() -> *mut PyNumberMethods {
	*FLOAT_NUMBER_METHODS as *mut PyNumberMethods
}

unsafe extern "C" fn hash_slot(object: *mut PyObject) -> isize {
	match unsafe { to_f64(object) } {
		Some(value) => hash_f64(value),
		None => -1,
	}
}

unsafe extern "C" fn bool_slot(object: *mut PyObject) -> c_int {
	match unsafe { to_f64(object) } {
		Some(0.0) => 0,
		Some(_) => 1,
		None => -1,
	}
}

unsafe extern "C" fn nb_float(object: *mut PyObject) -> *mut PyObject {
	match unsafe { to_f64(object) } {
		Some(value) => from_f64(value),
		None => raise_type_error("float expected"),
	}
}

unsafe extern "C" fn nb_negative(object: *mut PyObject) -> *mut PyObject {
	match unsafe { to_f64(object) } {
		Some(value) => from_f64(-value),
		None => raise_type_error("bad operand type for unary -"),
	}
}

unsafe extern "C" fn nb_absolute(object: *mut PyObject) -> *mut PyObject {
	match unsafe { to_f64(object) } {
		Some(value) => from_f64(value.abs()),
		None => raise_type_error("bad operand type for abs()"),
	}
}

unsafe extern "C" fn nb_positive(object: *mut PyObject) -> *mut PyObject {
	unsafe { nb_float(object) }
}

fn make_number_methods() -> PyNumberMethods {
	PyNumberMethods {
		nb_add: Some(crate::types::int::nb_add),
		nb_subtract: Some(crate::types::int::nb_subtract),
		nb_multiply: Some(crate::types::int::nb_multiply),
		nb_remainder: Some(crate::types::int::nb_remainder),
		nb_power: Some(crate::types::int::nb_power),
		nb_negative: Some(nb_negative),
		nb_positive: Some(nb_positive),
		nb_absolute: Some(nb_absolute),
		nb_bool: Some(bool_slot),
		nb_float: Some(nb_float),
		nb_floor_divide: Some(crate::types::int::nb_floor_divide),
		nb_true_divide: Some(crate::types::int::nb_true_divide),
		nb_reflected_add: Some(crate::types::int::nb_add),
		nb_reflected_subtract: Some(crate::types::int::nb_subtract),
		nb_reflected_multiply: Some(crate::types::int::nb_multiply),
		nb_reflected_remainder: Some(crate::types::int::nb_remainder),
		nb_reflected_power: Some(crate::types::int::nb_power),
		nb_reflected_floor_divide: Some(crate::types::int::nb_floor_divide),
		nb_reflected_true_divide: Some(crate::types::int::nb_true_divide),
		..PyNumberMethods::EMPTY
	}
}

fn raise_type_error(message: &str) -> *mut PyObject {
	unsafe { crate::abi::exc::pon_raise_type_error(message.as_ptr(), message.len()) }
}

// ---------------------------------------------------------------------------
// float type-object surface
// ---------------------------------------------------------------------------

/// One-shot installer for the builtin `float` type object's `tp_dict`
/// surface.  CPython exposes `__getformat__` and `fromhex` as type-level
/// callables; pon carries both as staticmethod descriptors around
/// receiverless native entries exactly like `bytes.fromhex`
/// (`abi::str_::install_binary_type_methods`).  `ty` is the GLOBAL `float`
/// type object ([`FLOAT_TYPE`], registered by
/// `abi::register_builtin_type_globals`); `descr::synthetic_type_attr`
/// triggers this on first type-level attribute access, and existing
/// `tp_dict` entries are kept.
pub(crate) fn ensure_float_type_methods_installed(ty: *mut PyType) {
	use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
	static INSTALLED: AtomicBool = AtomicBool::new(false);
	if ty.is_null() || INSTALLED.load(AtomicOrdering::SeqCst) {
		return;
	}
	// Pre-runtime call sites must not latch a no-op install: the function
	// allocations below need a live runtime.
	if crate::abi::runtime_type_type().is_null() {
		return;
	}
	if INSTALLED.swap(true, AtomicOrdering::SeqCst) {
		return;
	}
	let namespace = unsafe { (*ty).tp_dict.cast::<crate::types::type_::PyClassDict>() };
	let namespace = if namespace.is_null() {
		crate::types::type_::new_namespace()
	} else {
		namespace
	};
	for (method_name, entry) in [
		(
			"__getformat__",
			float_getformat_entry as unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject,
		),
		(
			"fromhex",
			float_fromhex_entry as unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject,
		),
	] {
		let interned = crate::intern::intern(method_name);
		if unsafe { (&*namespace).get(interned) }.is_some() {
			continue;
		}
		// SAFETY: Live builtin entry point with the runtime calling convention.
		let function = unsafe {
			crate::abi::pon_make_function(
				entry as *const u8,
				crate::builtins::variadic_arity(),
				interned,
			)
		};
		if function.is_null() {
			continue;
		}
		// SAFETY: Staticmethod carrier over the fresh receiverless entry.
		let descriptor = unsafe {
			crate::types::classmethod::new_staticmethod(
				crate::abi::staticmethod_builtin_type(),
				function,
			)
		};
		if !descriptor.is_null() {
			unsafe { (&mut *namespace).set(interned, descriptor) };
		}
	}
	for (method_name, entry) in [
		("hex", float_hex_entry as unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject),
		("is_integer", float_is_integer_entry),
		("__divmod__", float_divmod_entry::<false>),
		("__rdivmod__", float_divmod_entry::<true>),
		("as_integer_ratio", float_as_integer_ratio_entry),
		("conjugate", float_conjugate_entry),
	] {
		let interned = crate::intern::intern(method_name);
		if unsafe { (&*namespace).get(interned) }.is_some() {
			continue;
		}
		// SAFETY: Live builtin entry point with the runtime calling convention.
		let function = unsafe {
			crate::abi::pon_make_function(
				entry as *const u8,
				crate::builtins::variadic_arity(),
				interned,
			)
		};
		if !function.is_null() {
			crate::types::function::mark_native_method_descriptor(function);
			unsafe { (&mut *namespace).set(interned, function) };
		}
	}
	crate::types::int::install_native_methods(namespace, FLOAT_METHODS);
	for name in ["real", "imag"] {
		let interned = crate::intern::intern(name);
		if unsafe { (&*namespace).get(interned) }.is_none() {
			let descriptor = crate::descr::new_number_getset_descriptor(interned, ty);
			unsafe { (&mut *namespace).set(interned, descriptor) };
		}
	}
	unsafe {
		(*ty).tp_dict = namespace.cast::<PyObject>();
	}
	// GC rooting for the namespace values plus IC invalidation for any
	// AttrIC guarding the type object.
	crate::sync::register_namespaced_type(ty);
	crate::sync::type_modified(ty);
}

/// `float.__getformat__(typestr)`: `'IEEE, little-endian'` /
/// `'IEEE, big-endian'` selected by target endianness — Rust `f64`/`f32` are
/// IEEE 754 by definition, so the CPython "unknown" detection arm cannot
/// occur.  Message texts mirror the CPython 3.14 oracle byte-for-byte; the
/// staticmethod carrier means no receiver reaches the entry (type-level and
/// instance-level access both pass the format string alone).
unsafe extern "C" fn float_getformat_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	if argv.is_null() || argc != 1 {
		return raise_type_error(&format!(
			"float.__getformat__() takes exactly one argument ({argc} given)"
		));
	}
	// SAFETY: One live argument slot per the check above; tagged immediates
	// box through `untag_arg` so the type-name probe below reads a header.
	let argument = crate::tag::untag_arg(unsafe { *argv });
	if argument.is_null() {
		return ptr::null_mut();
	}
	let Some(kind) = (unsafe { crate::types::type_::unicode_text(argument) }) else {
		let got = unsafe { crate::types::dict::type_name(argument) }.unwrap_or("object");
		return raise_type_error(&format!("__getformat__() argument must be str, not {got}"));
	};
	if kind != "double" && kind != "float" {
		const MESSAGE: &str = "__getformat__() argument 1 must be 'double' or 'float'";
		// SAFETY: Raise helper with a static message.
		return unsafe { crate::abi::exc::pon_raise_value_error(MESSAGE.as_ptr(), MESSAGE.len()) };
	}
	const FORMAT: &str = if cfg!(target_endian = "little") {
		"IEEE, little-endian"
	} else {
		"IEEE, big-endian"
	};
	// SAFETY: Runtime string allocation helper; NULL on failure with the error set.
	unsafe { crate::abi::pon_const_str(FORMAT.as_ptr(), FORMAT.len()) }
}

/// `float.fromhex(text)`: `[sign][0x]H[.H][p[sign]D]`, infinities and NaNs.
/// Rust's standard parser has no hexadecimal floats.
unsafe extern "C" fn float_fromhex_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	if argv.is_null() || argc != 1 {
		return raise_type_error(&format!(
			"float.fromhex() takes exactly one argument ({argc} given)"
		));
	}
	// SAFETY: One live argument slot per the check above.
	let argument = crate::tag::untag_arg(unsafe { *argv });
	let Some(text) = (unsafe { crate::types::type_::unicode_text(argument) }) else {
		let got = unsafe { crate::types::dict::type_name(argument) }.unwrap_or("object");
		return raise_type_error(&format!("fromhex() argument must be str, not {got}"));
	};
	match parse_hex_float(text) {
		Ok(value) => from_f64(value),
		Err(HexFloatError::TooLarge) => crate::abi::exc::raise_kind_error_text(
			crate::types::exc::ExceptionKind::OverflowError,
			"hexadecimal value too large to represent as a float",
		),
		Err(HexFloatError::Invalid) => {
			const MESSAGE: &str = "invalid hexadecimal floating-point string";
			// SAFETY: Raise helper with a static message.
			unsafe { crate::abi::exc::pon_raise_value_error(MESSAGE.as_ptr(), MESSAGE.len()) }
		},
	}
}

fn parse_hex_float(text: &str) -> Result<f64, HexFloatError> {
	let mut s = text.trim();
	let sign = if let Some(rest) = s.strip_prefix('-') {
		s = rest;
		-1.0
	} else {
		if let Some(rest) = s.strip_prefix('+') {
			s = rest;
		}
		1.0
	};
	let lower = s.to_ascii_lowercase();
	return match lower.as_str() {
		"inf" | "infinity" => Ok(sign * f64::INFINITY),
		"nan" => Ok(f64::NAN),
		_ => parse_finite_hex_float(s).map(|value| sign * value),
	};
}

fn parse_finite_hex_float(text: &str) -> Result<f64, HexFloatError> {
	let digits = text
		.strip_prefix("0x")
		.or_else(|| text.strip_prefix("0X"))
		.unwrap_or(text);
	let (mantissa, exponent) = match digits.split_once(['p', 'P']) {
		Some((mantissa, exponent)) => {
			let number = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
			if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
				return Err(HexFloatError::Invalid);
			}
			// More digits than fit mean a huge or tiny value.
			let limit = if exponent.starts_with('-') {
				i64::MIN / 4
			} else {
				i64::MAX / 4
			};
			let exponent: i64 = exponent.parse().unwrap_or(limit);
			(mantissa, exponent.clamp(i64::MIN / 4, i64::MAX / 4))
		},
		None => (digits, 0),
	};
	let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
	if whole.is_empty() && fraction.is_empty() {
		return Err(HexFloatError::Invalid);
	}
	// The value is `bits * 2**exponent`, plus a little if `inexact`.
	let mut bits = 0u128;
	let mut exponent = exponent - 4 * fraction.len() as i64;
	let mut inexact = false;
	for ch in whole.chars().chain(fraction.chars()) {
		let digit = ch.to_digit(16).ok_or(HexFloatError::Invalid)?;
		if bits >> 124 == 0 {
			bits = bits << 4 | u128::from(digit);
		} else {
			inexact |= digit != 0;
			exponent += 4;
		}
	}
	if bits == 0 {
		return Ok(0.0);
	}
	let len = i64::from(128 - bits.leading_zeros());
	if exponent + len > 1024 {
		return Err(HexFloatError::TooLarge);
	}
	// Round to 53 bits, or fewer below the normal range; ties go to even.
	let lowest = (exponent + len - 53).max(-1074);
	let shift = lowest - exponent;
	if shift > 0 {
		let shift = u32::try_from(shift).unwrap_or(u32::MAX);
		let kept = bits.checked_shr(shift).unwrap_or(0);
		let half = 1u128.checked_shl(shift - 1).unwrap_or(0);
		let rest = bits - kept.checked_shl(shift).unwrap_or(0);
		let up = half != 0 && (rest > half || rest == half && (inexact || kept & 1 == 1));
		bits = kept + u128::from(up);
		exponent = lowest;
	}
	let value = scale(bits as f64, exponent as i32);
	if value.is_infinite() {
		Err(HexFloatError::TooLarge)
	} else {
		Ok(value)
	}
}

enum HexFloatError {
	Invalid,
	TooLarge,
}

/// `value * 2**exponent` for a result that is exact or too large.
pub(crate) fn scale(mut value: f64, mut exponent: i32) -> f64 {
	while exponent != 0 {
		let step = exponent.clamp(-1022, 1023);
		value *= f64::from_bits(((1023 + step) as u64) << 52);
		exponent -= step;
	}
	value
}

/// The value of an instance of a type derived from `float` by a C extension,
/// which begins like a `float`.
unsafe fn extension_value(object: *mut PyObject) -> Option<f64> {
	if object.is_null() || !crate::tag::is_heap(object) {
		return None;
	}
	let ty = unsafe { (*object).ob_type.cast_mut() };
	(unsafe { crate::capi::is_capi_class(ty) && crate::mro::is_subtype(ty, float_type()) })
		.then(|| unsafe { (*object.cast::<PyFloat>()).value })
}

fn float_receiver(argv: *mut *mut PyObject, argc: usize, name: &str) -> Result<f64, *mut PyObject> {
	if argv.is_null() || argc != 1 {
		let given = argc.saturating_sub(1);
		return Err(raise_type_error(&format!("float.{name}() takes no arguments ({given} given)")));
	}
	let receiver = crate::tag::untag_arg(unsafe { *argv });
	unsafe { to_f64(receiver).or_else(|| extension_value(receiver)) }.ok_or_else(|| {
		let got = unsafe { crate::types::dict::type_name(receiver) }.unwrap_or("object");
		raise_type_error(&format!(
			"descriptor '{name}' for 'float' objects doesn't apply to a '{got}' object"
		))
	})
}

unsafe extern "C" fn float_divmod_entry<const REFLECTED: bool>(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let name = if REFLECTED {
		"__rdivmod__"
	} else {
		"__divmod__"
	};
	if argc != 2 {
		return raise_type_error(&format!(
			"float.{name}() takes exactly one argument ({} given)",
			argc.saturating_sub(1)
		));
	}
	if let Err(raised) = float_receiver(argv, 1, name) {
		return raised;
	}
	let (receiver, other) = unsafe { (*argv, *argv.add(1)) };
	let value = crate::tag::untag_arg(other);
	let is_real = unsafe {
		to_f64(value).is_some() || crate::types::int::to_bigint_including_bool(value).is_some()
	};
	if !is_real {
		return unsafe { crate::abi::pon_not_implemented() };
	}
	if REFLECTED {
		crate::abi::number::divmod_objects(other, receiver)
	} else {
		crate::abi::number::divmod_objects(receiver, other)
	}
}

/// The methods behind the operators and conversions of `float`.
const FLOAT_METHODS: &[(&str, crate::types::int::Entry)] = &[
	("__add__", float_operator::<BINARY_ADD, false>),
	("__radd__", float_operator::<BINARY_ADD, true>),
	("__sub__", float_operator::<BINARY_SUB, false>),
	("__rsub__", float_operator::<BINARY_SUB, true>),
	("__mul__", float_operator::<BINARY_MUL, false>),
	("__rmul__", float_operator::<BINARY_MUL, true>),
	("__truediv__", float_operator::<BINARY_DIV, false>),
	("__rtruediv__", float_operator::<BINARY_DIV, true>),
	("__floordiv__", float_operator::<BINARY_FLOORDIV, false>),
	("__rfloordiv__", float_operator::<BINARY_FLOORDIV, true>),
	("__mod__", float_operator::<BINARY_MOD, false>),
	("__rmod__", float_operator::<BINARY_MOD, true>),
	("__pow__", float_operator::<BINARY_POW, false>),
	("__rpow__", float_operator::<BINARY_POW, true>),
	("__lt__", float_comparison::<RICH_LT>),
	("__le__", float_comparison::<RICH_LE>),
	("__eq__", float_comparison::<RICH_EQ>),
	("__ne__", float_comparison::<RICH_NE>),
	("__gt__", float_comparison::<RICH_GT>),
	("__ge__", float_comparison::<RICH_GE>),
	("__neg__", float_neg_entry),
	("__pos__", float_value_entry),
	("__abs__", float_abs_entry),
	("__float__", float_value_entry),
	("__hash__", float_hash_entry),
	("__bool__", float_bool_entry),
	("__int__", float_int_entry),
	("__trunc__", float_int_entry),
	("__floor__", float_floor_entry),
	("__ceil__", float_ceil_entry),
	("__round__", float_round_entry),
	("__getnewargs__", float_getnewargs_entry),
];

/// `real` or `imag` of a `float`.
pub(crate) unsafe fn component(object: *mut PyObject, name: u32) -> Option<*mut PyObject> {
	let value = unsafe { to_f64(crate::tag::untag_arg(object)) }?;
	match crate::intern::resolve(name)?.as_str() {
		"real" => Some(from_f64(value)),
		"imag" => Some(from_f64(0.0)),
		_ => None,
	}
}

/// Whether `object` is an operand that the methods of `float` accept.
unsafe fn is_real(object: *mut PyObject) -> bool {
	unsafe {
		to_f64(object).is_some() || crate::types::int::to_bigint_including_bool(object).is_some()
	}
}

/// The receiver of a method and its operands, of which there may be `most`.
unsafe fn float_operands<'a>(
	argv: *mut *mut PyObject,
	argc: usize,
	name: &str,
	most: usize,
) -> Result<(*mut PyObject, &'a [*mut PyObject]), *mut PyObject> {
	let value = float_receiver(argv, argc.min(1), name)?;
	if argc < 2 || argc - 1 > most {
		return Err(raise_type_error(&format!("expected 1 argument, got {}", argc - 1)));
	}
	let args = unsafe { core::slice::from_raw_parts(argv, argc) };
	let receiver = match unsafe { to_f64(args[0]) } {
		Some(_) => args[0],
		None => from_f64(value),
	};
	Ok((receiver, &args[1..]))
}

unsafe extern "C" fn float_operator<const OP: u8, const REFLECTED: bool>(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let most = if OP == BINARY_POW { 2 } else { 1 };
	let (receiver, operands) = match unsafe { float_operands(argv, argc, "operator", most) } {
		Ok(operands) => operands,
		Err(raised) => return raised,
	};
	if let Some(&modulus) = operands.get(1)
		&& unsafe { crate::types::dict::type_name(modulus) } != Some("NoneType")
	{
		return raise_type_error("pow() 3rd argument not allowed unless all arguments are integers");
	}
	let other = crate::tag::untag_arg(operands[0]);
	if !unsafe { is_real(other) } {
		return unsafe { crate::abi::pon_not_implemented() };
	}
	let (left, right) = if REFLECTED {
		(other, receiver)
	} else {
		(receiver, other)
	};
	unsafe { crate::abi::number::pon_binary_numeric_slot(OP, left, right) }
}

unsafe extern "C" fn float_comparison<const OP: u8>(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let (receiver, operands) = match unsafe { float_operands(argv, argc, "comparison", 1) } {
		Ok(operands) => operands,
		Err(raised) => return raised,
	};
	let other = crate::tag::untag_arg(operands[0]);
	if !unsafe { is_real(other) } {
		return unsafe { crate::abi::pon_not_implemented() };
	}
	unsafe { crate::abstract_op::rich_compare_numeric(OP, receiver, other) }
		.unwrap_or_else(|| unsafe { crate::abi::pon_not_implemented() })
}

unsafe extern "C" fn float_neg_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	float_receiver(argv, argc, "__neg__").map_or_else(|raised| raised, |value| from_f64(-value))
}

unsafe extern "C" fn float_abs_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	float_receiver(argv, argc, "__abs__").map_or_else(|raised| raised, |value| from_f64(value.abs()))
}

unsafe extern "C" fn float_value_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	float_receiver(argv, argc, "__float__").map_or_else(|raised| raised, from_f64)
}

unsafe extern "C" fn float_hash_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	float_receiver(argv, argc, "__hash__").map_or_else(
		|raised| raised,
		|value| crate::types::int::from_bigint(BigInt::from(hash_f64(value))),
	)
}

unsafe extern "C" fn float_bool_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	float_receiver(argv, argc, "__bool__")
		.map_or_else(|raised| raised, |value| crate::types::bool_::from_bool(value != 0.0))
}

fn integer_entry(
	argv: *mut *mut PyObject,
	argc: usize,
	name: &str,
	round: fn(f64) -> f64,
) -> *mut PyObject {
	float_receiver(argv, argc, name)
		.map_or_else(|raised| raised, |value| crate::types::int::from_f64_trunc(round(value)))
}

unsafe extern "C" fn float_int_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	integer_entry(argv, argc, "__int__", f64::trunc)
}

unsafe extern "C" fn float_floor_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	integer_entry(argv, argc, "__floor__", f64::floor)
}

unsafe extern "C" fn float_ceil_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	integer_entry(argv, argc, "__ceil__", f64::ceil)
}

unsafe extern "C" fn float_round_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let value = match float_receiver(argv, argc.min(1), "__round__") {
		Ok(value) => value,
		Err(raised) => return raised,
	};
	if argc > 2 {
		return raise_type_error(&format!("__round__ expected at most 1 argument, got {}", argc - 1));
	}
	let ndigits = (argc == 2).then(|| unsafe { *argv.add(1) });
	crate::native::builtins_batch::round_float(value, ndigits)
}

unsafe extern "C" fn float_getnewargs_entry(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	match float_receiver(argv, argc, "__getnewargs__") {
		Ok(value) => {
			let mut items = [from_f64(value)];
			unsafe { crate::abi::seq::pon_build_tuple(items.as_mut_ptr(), items.len()) }
		},
		Err(raised) => raised,
	}
}

unsafe extern "C" fn float_hex_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let value = match float_receiver(argv, argc, "hex") {
		Ok(value) => value,
		Err(raised) => return raised,
	};
	let bits = value.to_bits();
	let fraction = bits & ((1 << 52) - 1);
	let exponent = (bits >> 52 & 0x7ff) as i64;
	let sign = if value.is_sign_negative() { "-" } else { "" };
	let text = if !value.is_finite() {
		repr_f64(value)
	} else if value == 0.0 {
		format!("{sign}0x0.0p+0")
	} else if exponent == 0 {
		format!("{sign}0x0.{fraction:013x}p-1022")
	} else {
		format!("{sign}0x1.{fraction:013x}p{:+}", exponent - 1023)
	};
	unsafe { crate::abi::pon_const_str(text.as_ptr(), text.len()) }
}

unsafe extern "C" fn float_is_integer_entry(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	match float_receiver(argv, argc, "is_integer") {
		Ok(value) => crate::types::bool_::from_bool(value.is_finite() && value.trunc() == value),
		Err(raised) => raised,
	}
}

unsafe extern "C" fn float_conjugate_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	match float_receiver(argv, argc, "conjugate") {
		Ok(value) => from_f64(value),
		Err(raised) => raised,
	}
}

unsafe extern "C" fn float_as_integer_ratio_entry(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	use crate::types::exc::ExceptionKind;
	let value = match float_receiver(argv, argc, "as_integer_ratio") {
		Ok(value) => value,
		Err(raised) => return raised,
	};
	if value.is_nan() {
		let message = "cannot convert NaN to integer ratio";
		return crate::abi::exc::raise_kind_error_text(ExceptionKind::ValueError, message);
	}
	if value.is_infinite() {
		let message = "cannot convert Infinity to integer ratio";
		return crate::abi::exc::raise_kind_error_text(ExceptionKind::OverflowError, message);
	}
	let bits = value.to_bits();
	let field = (bits >> 52 & 0x7ff) as i32;
	let fraction = bits & ((1 << 52) - 1);
	let mut mantissa = if field == 0 {
		fraction
	} else {
		fraction | 1 << 52
	};
	let mut exponent = field.max(1) - 1075;
	if mantissa == 0 {
		exponent = 0;
	} else {
		let zeros = mantissa.trailing_zeros();
		mantissa >>= zeros;
		exponent += zeros as i32;
	}
	let mut numerator = BigInt::from(mantissa);
	let mut denominator = BigInt::from(1);
	if exponent > 0 {
		numerator <<= exponent as u32;
	} else {
		denominator <<= exponent.unsigned_abs();
	}
	if value.is_sign_negative() {
		numerator = -numerator;
	}
	let mut parts = [numerator, denominator].map(crate::types::int::from_bigint);
	unsafe { crate::abi::seq::pon_build_tuple(parts.as_mut_ptr(), parts.len()) }
}
