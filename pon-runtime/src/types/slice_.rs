//! Slice object implementation.

use core::{ffi::c_int, mem::offset_of, ptr};

use num_bigint::{BigInt, Sign};
use num_traits::{Signed, ToPrimitive, Zero};

use crate::{
	abi,
	intern::intern,
	object::{PyObject, PyObjectHeader, PyType, is_exact_type},
	types::{method, type_},
};

/// Boxed Python `slice` object.
#[repr(C)]
#[derive(Debug)]
pub struct PySlice {
	/// Common object header; this field must remain first.
	pub ob_base: PyObjectHeader,
	/// Lower bound object, usually `None`.
	pub start:   *mut PyObject,
	/// Upper bound object, usually `None`.
	pub stop:    *mut PyObject,
	/// Step object, usually `None`.
	pub step:    *mut PyObject,
}

/// Normalized `slice.indices(len)` result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SliceIndices {
	/// First index visited, already clamped to Python's slice rules.
	pub start: isize,
	/// Sentinel stop index, already clamped to Python's slice rules.
	pub stop:  isize,
	/// Non-zero step.
	pub step:  isize,
	/// Number of selected elements.
	pub len:   usize,
}

const BOUND_ERROR: &str = "slice indices must be integers or None or have an __index__ method";
const STEP_ERROR: &str = "slice step cannot be zero";

/// Prepares the subscript of a built-in sequence: `__index__` is called where
/// an integer is needed. Callers do this before they look at the sequence,
/// which the method can change. An `Err` leaves its exception raised.
pub(crate) fn resolve_key(key: *mut PyObject) -> Result<*mut PyObject, String> {
	if key.is_null() || crate::tag::is_small_int(key) {
		return Ok(key);
	}
	if abi::seq::is_slice(key) {
		let slice = unsafe { &*key.cast::<PySlice>() };
		let mut bounds = vec![slice.start, slice.stop, slice.step];
		let resolved = bounds.iter().all(|&bound| is_int_or_none(bound));
		let _roots = abi::scoped_roots(&bounds as *const _);
		// CPython's order: a zero step is rejected before the bounds are read.
		bounds[2] = resolve_bound(bounds[2])?;
		if bound_value(bounds[2])? == Some(0) {
			let kind = crate::types::exc::ExceptionKind::ValueError;
			crate::abi::exc::raise_kind_error_text(kind, STEP_ERROR);
			return Err(STEP_ERROR.to_owned());
		}
		if resolved {
			return Ok(key);
		}
		for bound in &mut bounds[..2] {
			*bound = resolve_bound(*bound)?;
		}
		let slice = unsafe { abi::seq::pon_build_slice(bounds[0], bounds[1], bounds[2]) };
		return if slice.is_null() {
			Err("slice allocation failed".to_owned())
		} else {
			Ok(slice)
		};
	}
	let index = if is_int(key) {
		key
	} else if has_index(key) {
		let index = unsafe { abi::number::pon_index(key) };
		if index.is_null() {
			return Err("__index__ failed".to_owned());
		}
		index
	} else {
		return Ok(key);
	};
	if unsafe { crate::types::int::to_i64_including_bool(index) }.is_none() {
		let message = "cannot fit 'int' into an index-sized integer";
		let kind = crate::types::exc::ExceptionKind::IndexError;
		crate::abi::exc::raise_kind_error_text(kind, message);
		return Err(message.to_owned());
	}
	Ok(index)
}

/// An optional `start` or `stop` argument, limited to the range of `isize`.
pub(crate) fn bound_arg(value: *mut PyObject, default: isize) -> Result<isize, String> {
	Ok(bound_value(resolve_bound(value)?)?.unwrap_or(default))
}

/// An integer argument that must fit `isize`.
pub(crate) fn ssize_arg(value: *mut PyObject) -> Result<isize, String> {
	let index = unsafe { abi::number::pon_index(value) };
	if index.is_null() {
		return Err(index_error(value));
	}
	unsafe { index_isize(index) }.ok_or_else(|| {
		let message = "Python int too large to convert to C ssize_t";
		let kind = crate::types::exc::ExceptionKind::OverflowError;
		crate::abi::exc::raise_kind_error_text(kind, message);
		message.to_owned()
	})
}

/// Positions a resolved slice selects from a sequence of `len` elements.
pub(crate) fn normalize_slice(slice: &PySlice, len: usize) -> Result<SliceIndices, String> {
	let len =
		isize::try_from(len).map_err(|_| "sequence is too large for slice indices".to_owned())?;
	// The step can be negated.
	let step = bound_value(slice.step)?.unwrap_or(1).max(-isize::MAX);
	if step == 0 {
		return Err(STEP_ERROR.to_owned());
	}
	let (first, last) = if step > 0 { (0, len) } else { (-1, len - 1) };
	let clamp = |value: isize| {
		let value = if value < 0 {
			value.saturating_add(len)
		} else {
			value
		};
		value.clamp(first, last)
	};
	let start = bound_value(slice.start)?.map_or(if step > 0 { first } else { last }, clamp);
	let stop = bound_value(slice.stop)?.map_or(if step > 0 { last } else { first }, clamp);
	let distance = if step > 0 { stop - start } else { start - stop };
	let len = if distance <= 0 {
		0
	} else {
		(distance - 1) as usize / step.unsigned_abs() + 1
	};
	Ok(SliceIndices { start, stop, step, len })
}

/// `slice.indices`: like [`normalize_slice`], for integers of any size.
pub(crate) fn exact_indices(
	slice: &PySlice,
	len: &BigInt,
) -> Result<(BigInt, BigInt, BigInt), String> {
	let exact = |value: *mut PyObject| -> Result<Option<BigInt>, String> {
		let value = resolve_bound(value)?;
		if unsafe { is_none(value) } {
			return Ok(None);
		}
		unsafe { crate::types::int::to_bigint_including_bool(value) }
			.map(Some)
			.ok_or_else(bound_error)
	};
	let step = exact(slice.step)?.unwrap_or_else(|| BigInt::from(1));
	if step.is_zero() {
		return Err(STEP_ERROR.to_owned());
	}
	let forward = step.is_positive();
	let (first, last) = if forward {
		(BigInt::ZERO, len.clone())
	} else {
		(BigInt::from(-1), len - 1)
	};
	let clamp = |value: BigInt| {
		let value = if value.is_negative() {
			value + len
		} else {
			value
		};
		value.max(first.clone()).min(last.clone())
	};
	let start = exact(slice.start)?.map(clamp);
	let stop = exact(slice.stop)?.map(clamp);
	let (low, high) = (first.clone(), last.clone());
	let (start_default, stop_default) = if forward { (low, high) } else { (high, low) };
	Ok((start.unwrap_or(start_default), stop.unwrap_or(stop_default), step))
}

fn is_int(value: *mut PyObject) -> bool {
	crate::tag::is_small_int(value)
		|| unsafe {
			crate::types::bool_::is_exact_bool(value) || crate::types::int::is_exact_int(value)
		}
}

fn is_int_or_none(value: *mut PyObject) -> bool {
	is_int(value) || unsafe { is_none(value) }
}

fn has_index(value: *mut PyObject) -> bool {
	unsafe {
		crate::types::type_::payload_subclass_value(value).is_some_and(is_int)
			|| !crate::descr::lookup_in_type((*value).ob_type.cast_mut(), intern("__index__"))
				.is_null()
	}
}

/// Whether `value` is an integer or has an `__index__` method.
pub(crate) fn can_index(value: *mut PyObject) -> bool {
	is_int(value) || has_index(value)
}

fn resolve_bound(value: *mut PyObject) -> Result<*mut PyObject, String> {
	if value.is_null() {
		return Err(bound_error());
	}
	if is_int_or_none(value) {
		return Ok(value);
	}
	if !has_index(value) {
		return Err(bound_error());
	}
	let index = unsafe { abi::number::pon_index(value) };
	if index.is_null() {
		Err("__index__ failed".to_owned())
	} else {
		Ok(index)
	}
}

fn bound_value(value: *mut PyObject) -> Result<Option<isize>, String> {
	if value.is_null() {
		return Err(bound_error());
	}
	if let Some(value) = unsafe { crate::types::int::to_i64_including_bool(value) } {
		return Ok(Some(value as isize));
	}
	if unsafe { is_none(value) } {
		return Ok(None);
	}
	match unsafe { crate::types::int::to_bigint(value) }.map(|value| value.sign()) {
		Some(Sign::Minus) => Ok(Some(isize::MIN)),
		Some(_) => Ok(Some(isize::MAX)),
		None => Err(bound_error()),
	}
}

/// Raises the error for a bound that is not an integer.
pub(crate) fn bound_error() -> String {
	raise_type_error(BOUND_ERROR);
	BOUND_ERROR.to_owned()
}

/// Installs Python-visible slice attributes and methods on the runtime slice
/// type.
pub fn install_slice_slots(ty: &mut PyType) {
	ty.tp_getattro = Some(slice_getattro);
	ty.tp_richcmp = Some(slice_richcmp);
}

/// Compares slices as `(start, stop, step)` tuples, like CPython.
unsafe extern "C" fn slice_richcmp(
	left: *mut PyObject,
	right: *mut PyObject,
	op: c_int,
) -> *mut PyObject {
	use crate::abstract_op::{RICH_EQ, RICH_GE, RICH_LE, RICH_NE, rich_compare};
	let left_type = unsafe { (*left).ob_type };
	if !unsafe { is_exact_type(right, left_type) } {
		return unsafe { crate::abi::pon_not_implemented() };
	}
	let Ok(op) = u8::try_from(op) else {
		return unsafe { crate::abi::pon_not_implemented() };
	};
	let left = unsafe { &*left.cast::<PySlice>() };
	let right = unsafe { &*right.cast::<PySlice>() };
	for (left, right) in
		[left.start, left.stop, left.step]
			.into_iter()
			.zip([right.start, right.stop, right.step])
	{
		if left == right {
			continue;
		}
		let equal = unsafe { rich_compare(RICH_EQ, left, right) };
		if equal.is_null() {
			return ptr::null_mut();
		}
		match unsafe { crate::abi::pon_is_true(equal) } {
			0 => {},
			1 => continue,
			_ => return ptr::null_mut(),
		}
		// The first unequal pair decides the result.
		return match op {
			RICH_EQ => crate::types::bool_::from_bool(false),
			RICH_NE => crate::types::bool_::from_bool(true),
			_ => unsafe { rich_compare(op, left, right) },
		};
	}
	crate::types::bool_::from_bool(matches!(op, RICH_EQ | RICH_LE | RICH_GE))
}

unsafe extern "C" fn slice_getattro(object: *mut PyObject, name: *mut PyObject) -> *mut PyObject {
	let Some(name) = (unsafe { type_::unicode_text(name) }) else {
		return raise_type_error("slice attribute name must be str");
	};
	let slice = unsafe { &*object.cast::<PySlice>() };
	match name {
		"start" => slice.start,
		"stop" => slice.stop,
		"step" => slice.step,
		"indices" => bound_indices_method(object),
		_ => crate::abi::exc::raise_attribute_error_text(&format!(
			"'slice' object has no attribute '{name}'"
		)),
	}
}

fn bound_indices_method(receiver: *mut PyObject) -> *mut PyObject {
	let function = unsafe {
		crate::abi::pon_make_function(slice_indices_entry as *const u8, 2, intern("indices"))
	};
	if function.is_null() {
		return ptr::null_mut();
	}
	match method::new_bound_method(function, receiver) {
		Ok(method) => method.cast::<PyObject>(),
		Err(message) => raise_type_error(&message),
	}
}

unsafe extern "C" fn slice_indices_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let Some(args) = (unsafe { argv_slice(argv, argc) }) else {
		return raise_type_error("slice.indices() received a null argv pointer");
	};
	if args.len() != 2 {
		return raise_type_error(&format!(
			"slice.indices() takes exactly one argument ({} given)",
			args.len().saturating_sub(1)
		));
	}
	let slice = unsafe { &*args[0].cast::<PySlice>() };
	let length = unsafe { abi::number::pon_index(args[1]) };
	if length.is_null() {
		return ptr::null_mut();
	}
	let Some(length) = (unsafe { crate::types::int::to_bigint_including_bool(length) }) else {
		return raise_type_error(&index_error(args[1]));
	};
	if length.is_negative() {
		return raise_value_error("length should not be negative");
	}
	match exact_indices(slice, &length) {
		Ok((start, stop, step)) => {
			let mut values = [start, stop, step].map(crate::types::int::from_bigint);
			unsafe { crate::abi::seq::pon_build_tuple(values.as_mut_ptr(), values.len()) }
		},
		Err(message) if message == STEP_ERROR => raise_value_error(&message),
		// The exception is already raised.
		Err(_) => ptr::null_mut(),
	}
}

unsafe fn index_isize(object: *mut PyObject) -> Option<isize> {
	if let Some(value) = unsafe { crate::types::bool_::to_bool(object) } {
		return Some(isize::from(value));
	}
	unsafe { crate::types::int::to_bigint(object).and_then(|value| value.to_isize()) }
}

fn index_error(object: *mut PyObject) -> String {
	format!("'{}' object cannot be interpreted as an integer", type_name(object))
}

unsafe fn is_none(object: *mut PyObject) -> bool {
	let none_type = abi::runtime_none_type();
	!none_type.is_null() && unsafe { is_exact_type(object, none_type) }
}

fn type_name(object: *mut PyObject) -> &'static str {
	if object.is_null() {
		return "NULL";
	}
	let ty = unsafe { (*object).ob_type };
	if ty.is_null() {
		return "object";
	}
	unsafe { (*ty).name() }
}

unsafe fn argv_slice<'a>(argv: *mut *mut PyObject, argc: usize) -> Option<&'a [*mut PyObject]> {
	if argc == 0 {
		Some(&[])
	} else if argv.is_null() {
		None
	} else {
		Some(unsafe { core::slice::from_raw_parts(argv, argc) })
	}
}

fn raise_type_error(message: &str) -> *mut PyObject {
	unsafe { crate::abi::exc::pon_raise_type_error(message.as_ptr(), message.len()) }
}

fn raise_value_error(message: &str) -> *mut PyObject {
	unsafe { crate::abi::exc::pon_raise_value_error(message.as_ptr(), message.len()) }
}

/// Traces the boxed bound values stored in a slice.
///
/// # Safety
///
/// `object` must be NULL or point to a live [`PySlice`] allocation.
pub unsafe extern "C" fn trace_slice(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	let slice = unsafe { &*object.cast::<PySlice>() };
	for child in [slice.start, slice.stop, slice.step] {
		if !child.is_null() {
			visitor(child.cast::<u8>());
		}
	}
}

const _: () = {
	assert!(offset_of!(PySlice, ob_base) == 0);
};
