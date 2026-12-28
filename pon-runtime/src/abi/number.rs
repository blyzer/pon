//! Numeric helper family namespace.
//!
//! The Phase-B numeric ABI owns the tier-0 behavior for built-in numeric
//! objects.  It keeps the legacy `pon_const_int`/`pon_binary_add` path working
//! while routing concrete int/bool/float/complex operands through real numeric
//! semantics before falling back to generic slot dispatch for foreign objects.

use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_traits::{Signed, ToPrimitive, Zero};

use crate::{
	abstract_op,
	feedback::FeedbackCell,
	object::PyObject,
	types::{bool_, complex_, float, int},
};

/// Numeric operation selector passed through the helper ABI.
pub type NumberOp = u8;

pub use abstract_op::{
	BINARY_ADD, BINARY_AND, BINARY_DIV, BINARY_FLOORDIV, BINARY_LSHIFT, BINARY_MATMUL, BINARY_MOD,
	BINARY_MUL, BINARY_OR, BINARY_POW, BINARY_RSHIFT, BINARY_SUB, BINARY_XOR, UNARY_INVERT,
	UNARY_NEG, UNARY_POS,
};

enum NumericValue {
	IntI64(i64),
	Int(BigInt),
	Float(f64),
	Complex(f64, f64),
}

/// Creates a boxed Python `float`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_const_float(value: f64) -> *mut PyObject {
	super::catch_object_helper(|| float::from_f64(value))
}

/// Creates a boxed Python `bool` singleton.  Any non-zero argument is true.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_const_bool(value: i32) -> *mut PyObject {
	super::catch_object_helper(|| bool_::from_bool(value != 0))
}

/// Creates a boxed Python `complex`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_const_complex(real: f64, imag: f64) -> *mut PyObject {
	super::catch_object_helper(|| complex_::from_f64s(real, imag))
}

/// Creates a boxed Python `int` from an integer-literal token wider than
/// `i64`: `len` UTF-8 bytes at `ptr`, decimal or `0b`/`0o`/`0x` prefixed,
/// `_` separators allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_const_bigint(ptr: *const u8, len: usize) -> *mut PyObject {
	super::catch_object_helper(|| {
		if ptr.is_null() {
			return super::return_null_with_error("bigint literal pointer is null");
		}
		// SAFETY: The caller supplies `len` bytes at non-null `ptr`.
		let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
		let Ok(text) = core::str::from_utf8(bytes) else {
			return super::return_null_with_error("bigint literal is not valid UTF-8");
		};
		int::from_literal_token(text)
	})
}

/// The tagged form of an `int` that has one, and NULL for any other object. It
/// never sets an exception.
///
/// TAG-OK: a tagged int is returned as it is.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_small_int(object: *mut PyObject) -> *mut PyObject {
	if crate::tag::is_small_int(object) {
		return object;
	}
	if !crate::tag::is_heap(object) || object.is_null() || !unsafe { super::is_boxed_int(object) } {
		return core::ptr::null_mut();
	}
	// An int too wide for this field has zero in it.
	match unsafe { (*object.cast::<crate::object::PyLong>()).value } {
		0 => unsafe { int::to_exact_inline_i64(object) },
		value => Some(value),
	}
	.and_then(crate::tag::try_tag_small_int)
	.unwrap_or(core::ptr::null_mut())
}

/// Dispatches a Python binary operation and returns NULL with the current
/// exception set on error.
///
/// TAG-OK: tagged integer operands are consumed by `numeric_value` before boxed
/// fallback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_binary_op(
	op: NumberOp,
	a: *mut PyObject,
	b: *mut PyObject,
	feedback: *mut FeedbackCell,
) -> *mut PyObject {
	unsafe { super::record_feedback_binary(feedback, a, b) };
	unsafe { binary_op_with_flavor(op, a, b, false) }
}

/// Shared binary entry with the terminal-TypeError flavor threaded through
/// (`|` vs `|=`).  Numeric pairs compute directly; a numeric-domain
/// `NotImplemented` (`1.5 | 2`, `1 @ 2`) re-enters the full slot dispatch so
/// reflected slots and Python dunders still get a look before the
/// operand-typed TypeError.
pub(crate) unsafe fn binary_op_with_flavor(
	op: NumberOp,
	a: *mut PyObject,
	b: *mut PyObject,
	inplace: bool,
) -> *mut PyObject {
	if let Some(result) = bool_bitwise_result(op, a, b) {
		return result;
	}
	if !crate::tag::is_small_int(a) || !crate::tag::is_small_int(b) {
		if let Some(result) = unsafe { abstract_op::class_number_operator(op, inplace, a, b) } {
			return result;
		}
	}
	super::catch_object_helper(|| match unsafe { (numeric_value(a), numeric_value(b)) } {
		(Some(left), Some(right)) => {
			let result = binary_numeric(op, left, right);
			if !result.is_null() && unsafe { abstract_op::is_not_implemented(result) } {
				unsafe { binary_fallback(op, a, b, inplace) }
			} else {
				result
			}
		},
		_ => unsafe { binary_fallback(op, a, b, inplace) },
	})
}

pub unsafe fn pon_binary_numeric_slot(
	op: NumberOp,
	a: *mut PyObject,
	b: *mut PyObject,
) -> *mut PyObject {
	if let Some(result) = bool_bitwise_result(op, a, b) {
		return result;
	}
	super::catch_object_helper(|| match unsafe { (numeric_value(a), numeric_value(b)) } {
		(Some(left), Some(right)) => binary_numeric(op, left, right),
		// Foreign operand: report NotImplemented so `abstract_op::binary_op`
		// falls through to reflected slots, Python-level dunders, and the
		// payload-subclass terminus instead of aborting (CPython slots return
		// NotImplemented for operands they do not handle).
		_ => unsafe { super::pon_not_implemented() },
	})
}

fn bool_bitwise_result(op: NumberOp, a: *mut PyObject, b: *mut PyObject) -> Option<*mut PyObject> {
	if !matches!(op, BINARY_AND | BINARY_OR | BINARY_XOR) {
		return None;
	}
	let (Some(left), Some(right)) = (unsafe { bool_::to_bool(a) }, unsafe { bool_::to_bool(b) })
	else {
		return None;
	};
	let result = match op {
		BINARY_AND => left & right,
		BINARY_OR => left | right,
		BINARY_XOR => left ^ right,
		_ => unreachable!(),
	};
	Some(bool_::from_bool(result))
}

/// Phase-B helper-table alias for binary numeric dispatch.
///
/// TAG-OK: `pon_binary_op` handles tagged operands before boxed fallback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_number_binary(
	op: NumberOp,
	a: *mut PyObject,
	b: *mut PyObject,
	feedback: *mut FeedbackCell,
) -> *mut PyObject {
	unsafe { pon_binary_op(op, a, b, feedback) }
}

/// Dispatches a Python unary operation and returns NULL with the current
/// exception set on error.
///
/// TAG-OK: tagged integer operands are consumed by `numeric_value` before boxed
/// fallback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_unary_op(
	op: NumberOp,
	a: *mut PyObject,
	feedback: *mut FeedbackCell,
) -> *mut PyObject {
	unsafe { super::record_feedback_unary(feedback, a) };
	super::catch_object_helper(|| {
		if op == UNARY_INVERT {
			if let Some(value) = unsafe { bool_::to_bool(a) } {
				let category = crate::abi::exception_type_object(
					crate::types::exc::ExceptionKind::DeprecationWarning,
				)
				.cast::<PyObject>();
				if unsafe {
					crate::capi::warn_ex(
						category,
						c"Bitwise inversion '~' on bool is deprecated, use 'not' for logical negation",
						1,
					)
				} < 0
				{
					return core::ptr::null_mut();
				}
				return int::from_i64(if value { -2 } else { -1 });
			}
		}
		let name = match op {
			UNARY_NEG => "__neg__",
			UNARY_POS => "__pos__",
			_ => "__invert__",
		};
		if let Some(result) = unsafe { abstract_op::class_unary_operator(name, a) } {
			return result;
		}
		match unsafe { numeric_value(a) } {
			Some(value) => unary_numeric(op, value),
			None => unsafe { unary_fallback(op, a) },
		}
	})
}

/// Phase-B helper-table alias for unary numeric dispatch.
///
/// TAG-OK: `pon_unary_op` handles tagged operands before boxed fallback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_number_unary(
	op: NumberOp,
	a: *mut PyObject,
	feedback: *mut FeedbackCell,
) -> *mut PyObject {
	unsafe { pon_unary_op(op, a, feedback) }
}

/// Augmented assignment: the receiver's in-place slot/`__i*__` dunder runs
/// first (CPython `binary_iop1`; PEP 584 `dict.__ior__` mutates and returns
/// the SAME object); anything unhandled falls back to the plain binary
/// dispatch, whose terminal TypeError uses the `=`-suffixed spelling.
///
/// TAG-OK: exact tagged-int receivers have no in-place hooks and go through the
/// numeric path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_number_inplace(
	op: NumberOp,
	a: *mut PyObject,
	b: *mut PyObject,
	feedback: *mut FeedbackCell,
) -> *mut PyObject {
	unsafe { super::record_feedback_binary(feedback, a, b) };
	super::catch_object_helper(|| {
		if crate::tag::is_small_int(a) && crate::tag::is_small_int(b) {
			if let (Some(left), Some(right)) = unsafe { (numeric_value(a), numeric_value(b)) } {
				let result = binary_numeric(op, left, right);
				if result.is_null() || !unsafe { abstract_op::is_not_implemented(result) } {
					return result;
				}
			}
		}
		unsafe { inplace_binary_fallback(op, a, b) }
	})
}

/// Implements `operator.index`: exact ints pass through, bool converts to `0`
/// or `1`, and non-indexable values raise `TypeError`.
///
/// TAG-OK: tagged small ints are already canonical exact-int values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_index(object: *mut PyObject) -> *mut PyObject {
	if crate::tag::is_small_int(object) {
		return object;
	}
	let Some(object) = normalize_tagged_arg(object) else {
		return core::ptr::null_mut();
	};
	super::catch_object_helper(|| {
		unsafe {
			install_runtime_int_slots(object);
			if let Some(value) = int::to_bigint(object) {
				return int::from_bigint(value);
			}
			if let Some(value) = bool_::to_bool(object) {
				return int::from_i64(if value { 1 } else { 0 });
			}
		}
		// `__index__` protocol (numpy integer scalars, enum-like wrappers):
		// dispatch through the type's descriptor, which covers C `nb_index`
		// slots via their bridged class-dict wrappers.
		let ty = if object.is_null() || !crate::tag::is_heap(object) {
			core::ptr::null_mut()
		} else {
			let raw = unsafe { (*object).ob_type.cast_mut() };
			crate::capi::twin::registered_native_of_foreign(raw.cast()).unwrap_or(raw)
		};
		if !ty.is_null() {
			let hook = unsafe { crate::descr::lookup_in_type(ty, crate::intern::intern("__index__")) };
			if !hook.is_null() {
				let bound = unsafe { crate::descr::descriptor_get(hook, object, ty) };
				if bound.is_null() {
					return core::ptr::null_mut();
				}
				let result = unsafe { crate::abi::pon_call(bound, core::ptr::null_mut(), 0) };
				if result.is_null() {
					return core::ptr::null_mut();
				}
				if let Some(value) = unsafe { int::to_bigint(result) } {
					return int::from_bigint(value);
				}
				return raise_type_error("__index__ returned non-int");
			}
		}
		raise_type_error("object cannot be interpreted as an integer")
	})
}

/// Implements `abs()` for built-in numeric objects.
#[must_use]
pub fn abs_object(object: *mut PyObject) -> *mut PyObject {
	super::catch_object_helper(|| {
		unsafe {
			install_runtime_int_slots(object);
			if let Some(result) = abstract_op::class_unary_operator("__abs__", object) {
				return result;
			}
		}
		match unsafe { numeric_value(object) } {
			Some(NumericValue::IntI64(value)) => value
				.checked_abs()
				.map_or_else(|| int::from_bigint(BigInt::from(value).abs()), int::from_i64),
			Some(NumericValue::Int(value)) => int::from_bigint(value.abs()),
			Some(NumericValue::Float(value)) => float::from_f64(value.abs()),
			Some(NumericValue::Complex(real, imag)) => complex_absolute(real, imag),
			None => raise_type_error("bad operand type for abs()"),
		}
	})
}

/// Implements `divmod()` for built-in int and float operands.
#[must_use]
pub fn divmod_objects(left: *mut PyObject, right: *mut PyObject) -> *mut PyObject {
	super::catch_object_helper(|| {
		unsafe {
			install_runtime_int_slots(left);
			install_runtime_int_slots(right);
		}
		match unsafe { (numeric_value(left), numeric_value(right)) } {
			(Some(left), Some(right)) => {
				if let (Some(left), Some(right)) =
					(numeric_int_bigint(&left), numeric_int_bigint(&right))
				{
					divmod_ints(&left, &right)
				} else {
					divmod_reals(left, right)
				}
			},
			_ => raise_type_error("unsupported operands for divmod()"),
		}
	})
}

pub(crate) fn divmod_ints(left: &BigInt, right: &BigInt) -> *mut PyObject {
	if right.is_zero() {
		return raise_zero_division_error("division by zero");
	}
	let (quotient, remainder) = left.div_mod_floor(right);
	let mut values = [int::from_bigint(quotient), int::from_bigint(remainder)];
	unsafe { crate::abi::seq::pon_build_tuple(values.as_mut_ptr(), values.len()) }
}

/// `(left // right, left % right)`. The remainder is exact and has the sign of
/// `right`.
fn float_div_mod(left: f64, right: f64) -> (f64, f64) {
	let mut remainder = left % right;
	let mut quotient = (left - remainder) / right;
	if remainder == 0.0 {
		remainder = 0.0_f64.copysign(right);
	} else if (right < 0.0) != (remainder < 0.0) {
		remainder += right;
		quotient -= 1.0;
	}
	if quotient == 0.0 {
		return (0.0_f64.copysign(left / right), remainder);
	}
	let floor = quotient.floor();
	(
		if quotient - floor > 0.5 {
			floor + 1.0
		} else {
			floor
		},
		remainder,
	)
}

fn divmod_reals(left: NumericValue, right: NumericValue) -> *mut PyObject {
	let Some(left) = real_as_f64(left) else {
		return raise_too_large_for_float("int too large to convert to float");
	};
	let Some(right) = real_as_f64(right) else {
		return raise_too_large_for_float("int too large to convert to float");
	};
	if right == 0.0 {
		return raise_zero_division_error("division by zero");
	}
	let (quotient, remainder) = float_div_mod(left, right);
	let mut values = [float::from_f64(quotient), float::from_f64(remainder)];
	unsafe { crate::abi::seq::pon_build_tuple(values.as_mut_ptr(), values.len()) }
}

/// Converts a Python numeric object to `f64`.
///
/// On error this follows the scalar-sentinel ABI shape: it sets the current
/// exception and returns `NaN`.
///
/// TAG-OK: tagged integer operands are converted directly by `numeric_value`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_number_as_f64(object: *mut PyObject) -> f64 {
	match super::catch_object_helper(|| {
		unsafe {
			install_runtime_int_slots(object);
		}
		match unsafe { numeric_value(object) } {
			Some(NumericValue::IntI64(value)) => float::from_f64(value as f64),
			Some(NumericValue::Int(value)) => match value.to_f64() {
				Some(value) => float::from_f64(value),
				None => raise_too_large_for_float("int too large to convert to float"),
			},
			Some(NumericValue::Float(value)) => float::from_f64(value),
			Some(NumericValue::Complex(..)) => raise_type_error("can't convert complex to float"),
			None => raise_type_error("a real number is required"),
		}
	}) {
		value if value.is_null() => f64::NAN,
		value => unsafe { float::to_f64(value).unwrap_or(f64::NAN) },
	}
}

unsafe fn install_runtime_int_slots(object: *mut PyObject) {
	if object.is_null() || !crate::tag::is_heap(object) {
		return;
	}
	unsafe { int::install_slots_for_object(object) };
}

fn normalize_tagged_arg(object: *mut PyObject) -> Option<*mut PyObject> {
	let normalized = crate::tag::untag_arg(object);
	if crate::tag::is_small_int(object) && normalized.is_null() {
		None
	} else {
		Some(normalized)
	}
}

fn normalize_binary_args(
	a: *mut PyObject,
	b: *mut PyObject,
) -> Option<(*mut PyObject, *mut PyObject)> {
	Some((normalize_tagged_arg(a)?, normalize_tagged_arg(b)?))
}

unsafe fn binary_fallback(
	op: NumberOp,
	a: *mut PyObject,
	b: *mut PyObject,
	inplace: bool,
) -> *mut PyObject {
	let Some((a, b)) = normalize_binary_args(a, b) else {
		return core::ptr::null_mut();
	};
	unsafe {
		install_runtime_int_slots(a);
		install_runtime_int_slots(b);
		abstract_op::binary_op_flavored(op, a, b, inplace)
	}
}

unsafe fn unary_fallback(op: NumberOp, a: *mut PyObject) -> *mut PyObject {
	let Some(a) = normalize_tagged_arg(a) else {
		return core::ptr::null_mut();
	};
	unsafe {
		install_runtime_int_slots(a);
		abstract_op::unary_op(op, a)
	}
}

unsafe fn inplace_binary_fallback(
	op: NumberOp,
	a: *mut PyObject,
	b: *mut PyObject,
) -> *mut PyObject {
	let Some((a, b)) = normalize_binary_args(a, b) else {
		return core::ptr::null_mut();
	};
	unsafe {
		install_runtime_int_slots(a);
		install_runtime_int_slots(b);
		if let Some(result) = abstract_op::try_inplace_binary(op, a, b) {
			return result;
		}
		binary_op_with_flavor(op, a, b, true)
	}
}

unsafe fn numeric_value(object: *mut PyObject) -> Option<NumericValue> {
	if let Some(value) = unsafe { int::to_exact_inline_i64_including_bool(object) } {
		return Some(NumericValue::IntI64(value));
	}
	if let Some(value) = unsafe { int::to_bigint(object) } {
		return Some(NumericValue::Int(value));
	}
	if let Some(value) = unsafe { float::to_f64(object) } {
		return Some(NumericValue::Float(value));
	}
	unsafe { complex_::to_f64s(object).map(|(real, imag)| NumericValue::Complex(real, imag)) }
}

fn binary_numeric(op: NumberOp, left: NumericValue, right: NumericValue) -> *mut PyObject {
	match (&left, &right) {
		(NumericValue::Complex(..), _) | (_, NumericValue::Complex(..)) => {
			binary_complex(op, left, right)
		},
		(NumericValue::Float(_), _) | (_, NumericValue::Float(_)) => binary_float(op, left, right),
		(NumericValue::IntI64(left), NumericValue::IntI64(right)) => binary_i64(op, *left, *right),
		(NumericValue::IntI64(left), NumericValue::Int(right)) => {
			binary_int(op, &BigInt::from(*left), right)
		},
		(NumericValue::Int(left), NumericValue::IntI64(right)) => {
			binary_int(op, left, &BigInt::from(*right))
		},
		(NumericValue::Int(left), NumericValue::Int(right)) => binary_int(op, left, right),
	}
}

fn numeric_int_bigint(value: &NumericValue) -> Option<BigInt> {
	match value {
		NumericValue::IntI64(value) => Some(BigInt::from(*value)),
		NumericValue::Int(value) => Some(value.clone()),
		NumericValue::Float(_) | NumericValue::Complex(..) => None,
	}
}

fn binary_i64(op: NumberOp, left: i64, right: i64) -> *mut PyObject {
	match op {
		BINARY_ADD => left
			.checked_add(right)
			.map_or_else(|| binary_i64_fallback(op, left, right), int::from_i64),
		BINARY_SUB => left
			.checked_sub(right)
			.map_or_else(|| binary_i64_fallback(op, left, right), int::from_i64),
		BINARY_MUL => left
			.checked_mul(right)
			.map_or_else(|| binary_i64_fallback(op, left, right), int::from_i64),
		BINARY_FLOORDIV => {
			if right == 0 {
				return raise_zero_division_error("division by zero");
			}
			if left == i64::MIN && right == -1 {
				binary_i64_fallback(op, left, right)
			} else {
				int::from_i64(Integer::div_floor(&left, &right))
			}
		},
		BINARY_MOD => {
			if right == 0 {
				return raise_zero_division_error("division by zero");
			}
			if left == i64::MIN && right == -1 {
				binary_i64_fallback(op, left, right)
			} else {
				int::from_i64(Integer::mod_floor(&left, &right))
			}
		},
		BINARY_AND => int::from_i64(left & right),
		BINARY_OR => int::from_i64(left | right),
		BINARY_XOR => int::from_i64(left ^ right),
		_ => binary_i64_fallback(op, left, right),
	}
}

fn binary_i64_fallback(op: NumberOp, left: i64, right: i64) -> *mut PyObject {
	binary_int(op, &BigInt::from(left), &BigInt::from(right))
}

pub(crate) fn binary_int(op: NumberOp, left: &BigInt, right: &BigInt) -> *mut PyObject {
	match op {
		BINARY_ADD => int::from_bigint(left + right),
		BINARY_SUB => int::from_bigint(left - right),
		BINARY_MUL => int::from_bigint(left * right),
		BINARY_FLOORDIV => {
			if right.is_zero() {
				return raise_zero_division_error("division by zero");
			}
			int::from_bigint(left.div_floor(right))
		},
		BINARY_MOD => {
			if right.is_zero() {
				return raise_zero_division_error("division by zero");
			}
			int::from_bigint(left.mod_floor(right))
		},
		BINARY_POW => pow_int(left, right),
		BINARY_LSHIFT => shift_int(left, right, true),
		BINARY_RSHIFT => shift_int(left, right, false),
		BINARY_AND => int::from_bigint(left & right),
		BINARY_OR => int::from_bigint(left | right),
		BINARY_XOR => int::from_bigint(left ^ right),
		BINARY_DIV if right.is_zero() => raise_zero_division_error("division by zero"),
		BINARY_DIV => match divide_ints(left, right) {
			quotient if quotient.is_infinite() => {
				raise_too_large_for_float("integer division result too large for a float")
			},
			quotient => float::from_f64(quotient),
		},
		// Numeric domain rejection (`1 @ 2`): NotImplemented lets the caller
		// run the full dispatch and raise the operand-typed TypeError.
		_ => unsafe { super::pon_not_implemented() },
	}
}

fn pow_int(left: &BigInt, right: &BigInt) -> *mut PyObject {
	if right.is_negative() {
		return match (int_as_f64(left), int_as_f64(right)) {
			(Some(0.0), _) => raise_zero_division_error("zero to a negative power"),
			(Some(left), Some(right)) => float::from_f64(left.powf(right)),
			_ => raise_too_large_for_float("int too large to convert to float"),
		};
	}
	let Some(exponent) = right.to_u32() else {
		return raise_value_error("exponent too large");
	};
	int::from_bigint(left.pow(exponent))
}

fn shift_int(left: &BigInt, right: &BigInt, left_shift: bool) -> *mut PyObject {
	if right.is_negative() {
		return raise_value_error("negative shift count");
	}
	let Some(shift) = right.to_usize() else {
		return raise_value_error("shift count too large");
	};
	if left_shift {
		int::from_bigint(left << shift)
	} else {
		int::from_bigint(left >> shift)
	}
}

fn binary_float(op: NumberOp, left: NumericValue, right: NumericValue) -> *mut PyObject {
	if matches!(
		op,
		BINARY_LSHIFT | BINARY_RSHIFT | BINARY_AND | BINARY_OR | BINARY_XOR | BINARY_MATMUL
	) {
		return unsafe { super::pon_not_implemented() };
	}
	let Some(left) = real_as_f64(left) else {
		return raise_too_large_for_float("int too large to convert to float");
	};
	let Some(right) = real_as_f64(right) else {
		return raise_too_large_for_float("int too large to convert to float");
	};

	match op {
		BINARY_ADD => float::from_f64(left + right),
		BINARY_SUB => float::from_f64(left - right),
		BINARY_MUL => float::from_f64(left * right),
		BINARY_DIV => {
			if right == 0.0 {
				raise_zero_division_error("division by zero")
			} else {
				float::from_f64(left / right)
			}
		},
		BINARY_FLOORDIV => {
			if right == 0.0 {
				raise_zero_division_error("division by zero")
			} else {
				float::from_f64(float_div_mod(left, right).0)
			}
		},
		BINARY_MOD => {
			if right == 0.0 {
				raise_zero_division_error("division by zero")
			} else {
				float::from_f64(float_div_mod(left, right).1)
			}
		},
		BINARY_POW => {
			// `0.0 ** w` raises for finite negative `w`; infinite or NaN
			// exponents keep the IEEE special-case results (float_pow).
			if left == 0.0 && right < 0.0 && right.is_finite() {
				raise_zero_division_error("zero to a negative power")
			} else if left < 0.0 && left.is_finite() && right.is_finite() && right.fract() != 0.0 {
				pow_complex((left, 0.0), (right, 0.0))
			} else {
				let power = left.powf(right);
				if power.is_infinite() && left.is_finite() && right.is_finite() {
					return raise_power_too_large();
				}
				float::from_f64(power)
			}
		},
		_ => unsafe { super::pon_not_implemented() },
	}
}

fn binary_complex(op: NumberOp, left: NumericValue, right: NumericValue) -> *mut PyObject {
	if !matches!(op, BINARY_ADD | BINARY_SUB | BINARY_MUL | BINARY_DIV | BINARY_POW) {
		return unsafe { super::pon_not_implemented() };
	}
	let left_is_real = !matches!(left, NumericValue::Complex(..));
	let right_is_real = !matches!(right, NumericValue::Complex(..));
	let Some((left_real, left_imag)) = as_complex(left) else {
		return raise_too_large_for_float("int too large to convert to float");
	};
	let Some((right_real, right_imag)) = as_complex(right) else {
		return raise_too_large_for_float("int too large to convert to float");
	};

	// A real number has no imaginary part, not even a zero whose sign counts.
	match (op, left_is_real, right_is_real) {
		(BINARY_ADD, true, _) => return complex_::from_f64s(left_real + right_real, right_imag),
		(BINARY_ADD, _, true) => return complex_::from_f64s(left_real + right_real, left_imag),
		(BINARY_SUB, true, _) => return complex_::from_f64s(left_real - right_real, -right_imag),
		(BINARY_SUB, _, true) => return complex_::from_f64s(left_real - right_real, left_imag),
		(BINARY_MUL, true, _) => {
			return complex_::from_f64s(left_real * right_real, left_real * right_imag);
		},
		(BINARY_MUL, _, true) => {
			return complex_::from_f64s(left_real * right_real, left_imag * right_real);
		},
		(BINARY_DIV, _, true) if right_real != 0.0 => {
			return complex_::from_f64s(left_real / right_real, left_imag / right_real);
		},
		(BINARY_DIV, true, _) if (right_real, right_imag) != (0.0, 0.0) => {
			let (real, imag) = divide_real_by_complex(left_real, (right_real, right_imag));
			return complex_::from_f64s(real, imag);
		},
		_ => {},
	}
	match op {
		BINARY_ADD => complex_::from_f64s(left_real + right_real, left_imag + right_imag),
		BINARY_SUB => complex_::from_f64s(left_real - right_real, left_imag - right_imag),
		BINARY_MUL => {
			let (real, imag) = multiply_complex((left_real, left_imag), (right_real, right_imag));
			complex_::from_f64s(real, imag)
		},
		BINARY_DIV => match divide_complex((left_real, left_imag), (right_real, right_imag)) {
			Some((real, imag)) => complex_::from_f64s(real, imag),
			None => raise_zero_division_error("division by zero"),
		},
		BINARY_POW => pow_complex((left_real, left_imag), (right_real, right_imag)),
		_ => unsafe { super::pon_not_implemented() },
	}
}

type ComplexParts = (f64, f64);

pub(crate) fn complex_absolute(real: f64, imag: f64) -> *mut PyObject {
	let radius = real.hypot(imag);
	if radius.is_infinite() && real.is_finite() && imag.is_finite() {
		return raise_too_large_for_float("absolute value too large");
	}
	float::from_f64(radius)
}

fn multiply_complex((mut a, mut b): ComplexParts, (mut c, mut d): ComplexParts) -> ComplexParts {
	let product = (a * c - b * d, a * d + b * c);
	if !product.0.is_nan() || !product.1.is_nan() {
		return product;
	}
	// As in C99, annex G: the product of an infinity is one.
	let zero_nan = |part: &mut f64| {
		if part.is_nan() {
			*part = 0.0_f64.copysign(*part);
		}
	};
	let mut infinite = false;
	if a.is_infinite() || b.is_infinite() {
		(a, b) = infinite_direction((a, b));
		zero_nan(&mut c);
		zero_nan(&mut d);
		infinite = true;
	}
	if c.is_infinite() || d.is_infinite() {
		(c, d) = infinite_direction((c, d));
		zero_nan(&mut a);
		zero_nan(&mut b);
		infinite = true;
	}
	if !infinite
		&& [a * c, b * d, a * d, b * c]
			.iter()
			.any(|part| part.is_infinite())
	{
		[&mut a, &mut b, &mut c, &mut d]
			.into_iter()
			.for_each(zero_nan);
		infinite = true;
	}
	if infinite {
		(f64::INFINITY * (a * c - b * d), f64::INFINITY * (a * d + b * c))
	} else {
		product
	}
}

/// The direction of a value with an infinite part.
fn infinite_direction((real, imag): ComplexParts) -> ComplexParts {
	let unit = |part: f64| f64::from(u8::from(part.is_infinite())).copysign(part);
	(unit(real), unit(imag))
}

/// Divides like CPython, by the larger part of the divisor first. `None` for a
/// division by zero.
fn divide_complex((a, b): ComplexParts, (c, d): ComplexParts) -> Option<ComplexParts> {
	if c == 0.0 && d == 0.0 {
		return None;
	}
	let quotient = if c.abs() >= d.abs() {
		let ratio = d / c;
		let divisor = c + d * ratio;
		((a + b * ratio) / divisor, (b - a * ratio) / divisor)
	} else {
		let ratio = c / d;
		let divisor = c * ratio + d;
		((a * ratio + b) / divisor, (b * ratio - a) / divisor)
	};
	if !quotient.0.is_nan() || !quotient.1.is_nan() {
		return Some(quotient);
	}
	let finite = |(real, imag): ComplexParts| real.is_finite() && imag.is_finite();
	let infinite = |(real, imag): ComplexParts| real.is_infinite() || imag.is_infinite();
	Some(if infinite((a, b)) && finite((c, d)) {
		let (x, y) = infinite_direction((a, b));
		(f64::INFINITY * (x * c + y * d), f64::INFINITY * (y * c - x * d))
	} else if infinite((c, d)) && finite((a, b)) {
		let (x, y) = infinite_direction((c, d));
		(0.0 * (a * x + b * y), 0.0 * (b * x - a * y))
	} else {
		quotient
	})
}

/// Like [`divide_complex`] for a dividend without an imaginary part.
fn divide_real_by_complex(a: f64, (c, d): ComplexParts) -> ComplexParts {
	let quotient = if c.abs() >= d.abs() {
		let ratio = d / c;
		let divisor = c + d * ratio;
		(a / divisor, (-a * ratio) / divisor)
	} else {
		let ratio = c / d;
		let divisor = c * ratio + d;
		((a * ratio) / divisor, -a / divisor)
	};
	if quotient.0.is_nan()
		&& quotient.1.is_nan()
		&& a.is_finite()
		&& (c.is_infinite() || d.is_infinite())
	{
		let (x, y) = infinite_direction((c, d));
		return (0.0 * (a * x), 0.0 * (-a * y));
	}
	quotient
}

fn pow_complex(base: ComplexParts, exponent: ComplexParts) -> *mut PyObject {
	let (real, imag) = exponent;
	let power = if exponent == (0.0, 0.0) {
		Some((1.0, 0.0))
	} else if imag == 0.0 && real.trunc() == real && real.abs() <= 100.0 {
		// Repeated multiplication is exact for small integers.
		let mut result = (1.0, 0.0);
		let mut square = base;
		let mut bits = real.abs() as u32;
		while bits != 0 {
			if bits & 1 == 1 {
				result = multiply_complex(result, square);
			}
			bits >>= 1;
			square = multiply_complex(square, square);
		}
		if real < 0.0 && base != (0.0, 0.0) {
			divide_complex((1.0, 0.0), result)
		} else if real < 0.0 {
			None
		} else {
			Some(result)
		}
	} else if base == (0.0, 0.0) {
		// CPython lets a NaN pass.
		(imag == 0.0 && (real >= 0.0 || real.is_nan())).then_some((0.0, 0.0))
	} else {
		let radius = base.0.hypot(base.1);
		let angle = base.1.atan2(base.0);
		let mut scale = radius.powf(real);
		let mut phase = angle * real;
		if imag != 0.0 {
			scale *= (-angle * imag).exp();
			phase += imag * radius.ln();
		}
		Some((scale * phase.cos(), scale * phase.sin()))
	};
	match power {
		None => raise_zero_division_error("zero to a negative or complex power"),
		Some((real, imag)) if real.is_infinite() || imag.is_infinite() => {
			raise_too_large_for_float("complex exponentiation")
		},
		Some((real, imag)) => complex_::from_f64s(real, imag),
	}
}

fn unary_numeric(op: NumberOp, value: NumericValue) -> *mut PyObject {
	match value {
		NumericValue::IntI64(value) => match op {
			UNARY_NEG => value
				.checked_neg()
				.map_or_else(|| int::from_bigint(-BigInt::from(value)), int::from_i64),
			UNARY_POS => int::from_i64(value),
			UNARY_INVERT => int::from_i64(!value),
			_ => raise_type_error(unary_unsupported_message(op)),
		},
		NumericValue::Int(value) => match op {
			UNARY_NEG => int::from_bigint(-value),
			UNARY_POS => int::from_bigint(value),
			UNARY_INVERT => int::from_bigint(!value),
			_ => raise_type_error(unary_unsupported_message(op)),
		},
		NumericValue::Float(value) => match op {
			UNARY_NEG => float::from_f64(-value),
			UNARY_POS => float::from_f64(value),
			UNARY_INVERT => raise_type_error(unary_unsupported_message(op)),
			_ => raise_type_error(unary_unsupported_message(op)),
		},
		NumericValue::Complex(real, imag) => match op {
			UNARY_NEG => complex_::from_f64s(-real, -imag),
			UNARY_POS => complex_::from_f64s(real, imag),
			UNARY_INVERT => raise_type_error(unary_unsupported_message(op)),
			_ => raise_type_error(unary_unsupported_message(op)),
		},
	}
}

/// `None` if the value is too large.
pub(crate) fn int_as_f64(value: &BigInt) -> Option<f64> {
	value.to_f64().filter(|value| value.is_finite())
}

/// The float nearest to `left / right`, infinite if that is too large.
fn divide_ints(left: &BigInt, right: &BigInt) -> f64 {
	const EXACT_BITS: u64 = f64::MANTISSA_DIGITS as u64;
	if left.bits() <= EXACT_BITS
		&& right.bits() <= EXACT_BITS
		&& let (Some(left), Some(right)) = (left.to_f64(), right.to_f64())
	{
		return left / right;
	}
	// Scale so that the integer quotient has 55 or 56 bits: two more than fit.
	let negative = (left.sign() == Sign::Minus) != (right.sign() == Sign::Minus);
	let signed = |magnitude: f64| if negative { -magnitude } else { magnitude };
	if left.is_zero() {
		return signed(0.0);
	}
	let shift = 55 - (left.bits() as i64 - right.bits() as i64);
	let (scaled_left, scaled_right) = if shift >= 0 {
		(left.magnitude() << shift as u64, right.magnitude().clone())
	} else {
		(left.magnitude().clone(), right.magnitude() << shift.unsigned_abs())
	};
	let (quotient, remainder) = scaled_left.div_rem(&scaled_right);
	let mut quotient = quotient.to_u64().unwrap_or(0);
	// Round once, to the bits that the result can hold; ties go to even.
	let bits = i64::from(64 - quotient.leading_zeros());
	let dropped = (bits - EXACT_BITS as i64).max(shift - 1074);
	if dropped > bits {
		return signed(0.0);
	}
	let half = 1u64 << (dropped - 1);
	let rest = quotient & ((half << 1) - 1);
	quotient >>= dropped;
	if rest > half || rest == half && (!remainder.is_zero() || quotient & 1 == 1) {
		quotient += 1;
	}
	signed(float::scale(quotient as f64, (dropped - shift).min(2000) as i32))
}

pub(crate) fn raise_too_large_for_float(message: &str) -> *mut PyObject {
	crate::abi::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::OverflowError, message)
}

/// `OverflowError(34, 'Numerical result out of range')`, from C's `pow`.
fn raise_power_too_large() -> *mut PyObject {
	let kind = crate::types::exc::ExceptionKind::OverflowError;
	let text = "Numerical result out of range";
	let mut args = vec![core::ptr::null_mut(); 2];
	let _roots = crate::abi::scoped_roots(&args as *const _);
	args[0] = unsafe { crate::abi::pon_const_int(i64::from(libc::ERANGE)) };
	args[1] = unsafe { crate::abi::pon_const_str(text.as_ptr(), text.len()) };
	if args.iter().any(|arg| arg.is_null()) {
		return core::ptr::null_mut();
	}
	let ty = crate::abi::exception_type_object(kind).cast::<PyObject>();
	let error = unsafe { crate::abi::pon_call(ty, args.as_mut_ptr(), args.len()) };
	if error.is_null() {
		return core::ptr::null_mut();
	}
	unsafe { crate::abi::exc::pon_raise(error, core::ptr::null_mut()) }
}

fn real_as_f64(value: NumericValue) -> Option<f64> {
	match value {
		NumericValue::IntI64(value) => Some(value as f64),
		NumericValue::Int(value) => int_as_f64(&value),
		NumericValue::Float(value) => Some(value),
		NumericValue::Complex(..) => None,
	}
}

fn as_complex(value: NumericValue) -> Option<(f64, f64)> {
	match value {
		NumericValue::IntI64(value) => Some((value as f64, 0.0)),
		NumericValue::Int(value) => int_as_f64(&value).map(|value| (value, 0.0)),
		NumericValue::Float(value) => Some((value, 0.0)),
		NumericValue::Complex(real, imag) => Some((real, imag)),
	}
}

fn raise_type_error(message: &str) -> *mut PyObject {
	unsafe { crate::abi::exc::pon_raise_type_error(message.as_ptr(), message.len()) }
}

fn raise_value_error(message: &str) -> *mut PyObject {
	unsafe { crate::abi::exc::pon_raise_value_error(message.as_ptr(), message.len()) }
}

fn raise_zero_division_error(message: &str) -> *mut PyObject {
	unsafe { crate::abi::exc::pon_raise_zero_division_error(message.as_ptr(), message.len()) }
}

fn unary_unsupported_message(op: NumberOp) -> &'static str {
	match op {
		UNARY_NEG => "bad operand type for unary -",
		UNARY_POS => "bad operand type for unary +",
		UNARY_INVERT => "bad operand type for unary ~",
		_ => "unknown unary numeric operation",
	}
}

#[cfg(test)]
mod tests {
	use core::ptr;
	use std::sync::MutexGuard;

	use num_bigint::BigInt;
	use num_traits::One;

	use super::*;
	use crate::{
		object::PyObject,
		thread_state::{pon_err_clear, test_state_lock},
	};

	fn init() -> MutexGuard<'static, ()> {
		let guard = test_state_lock();
		unsafe {
			assert_eq!(crate::abi::pon_runtime_init(), 0);
		}
		pon_err_clear();
		guard
	}

	fn str_object(text: &str) -> *mut PyObject {
		let object = unsafe { crate::abi::pon_const_str(text.as_ptr(), text.len()) };
		assert!(!object.is_null(), "failed to allocate test str {text:?}");
		object
	}

	fn parse_bigint(text: &str) -> BigInt {
		BigInt::parse_bytes(text.as_bytes(), 10).expect("valid decimal BigInt literal")
	}

	#[track_caller]
	fn assert_bigint_object(object: *mut PyObject, expected: BigInt) {
		assert!(!object.is_null());
		assert_eq!(unsafe { int::to_bigint(object) }, Some(expected));
	}

	#[track_caller]
	fn assert_binary_bigint(op: NumberOp, left: &BigInt, right: &BigInt, expected: BigInt) {
		let result = unsafe {
			pon_binary_op(
				op,
				int::from_bigint(left.clone()),
				int::from_bigint(right.clone()),
				ptr::null_mut(),
			)
		};
		assert_bigint_object(result, expected);
	}

	#[track_caller]
	fn assert_unary_bigint(op: NumberOp, value: &BigInt, expected: BigInt) {
		let result = unsafe { pon_unary_op(op, int::from_bigint(value.clone()), ptr::null_mut()) };
		assert_bigint_object(result, expected);
	}

	#[test]
	fn k3_numeric_bigint_spill_binary_and_unary_ops_keep_arbitrary_precision() {
		let _guard = init();
		let left = (BigInt::one() << 80_usize) + BigInt::from(123);
		let right = (BigInt::one() << 75_usize) - BigInt::from(77);
		assert_binary_bigint(BINARY_ADD, &left, &right, left.clone() + right.clone());
		assert_binary_bigint(BINARY_MUL, &left, &right, left.clone() * right.clone());
		assert_binary_bigint(BINARY_LSHIFT, &left, &BigInt::from(17), left.clone() << 17_usize);
		assert_binary_bigint(BINARY_RSHIFT, &left, &BigInt::from(9), left.clone() >> 9_usize);

		let negative = -((BigInt::one() << 84_usize) + BigInt::from(0x5a5a_u32));
		let mask = (BigInt::one() << 82_usize) - BigInt::from(0x1234_u32);
		assert_binary_bigint(BINARY_AND, &negative, &mask, negative.clone() & mask.clone());
		assert_binary_bigint(BINARY_OR, &negative, &mask, negative.clone() | mask.clone());
		assert_binary_bigint(BINARY_XOR, &negative, &mask, negative.clone() ^ mask.clone());
		assert_unary_bigint(UNARY_NEG, &negative, -negative.clone());
		assert_unary_bigint(UNARY_INVERT, &negative, !negative.clone());
	}

	#[test]
	fn k3_numeric_int_hash_matches_cpython_width_boundary_canaries() {
		let cases = [
			((BigInt::one() << 61_usize) - BigInt::from(1), 0_isize),
			(BigInt::one() << 61_usize, 1_isize),
			(BigInt::from(-1), -2_isize),
			(BigInt::one() << 64_usize, 8_isize),
		];

		for (value, expected) in cases {
			assert_eq!(int::hash_bigint(&value), expected, "hash({value})");
		}
	}

	#[test]
	fn k3_numeric_float_repr_matches_shortest_roundtrip_canaries() {
		let cases = [(0.1, "0.1"), (1.0, "1.0"), (-0.0, "-0.0"), (1e16, "1e+16"), (1e-5, "1e-05")];

		for (value, expected) in cases {
			assert_eq!(float::repr_f64(value), expected, "repr({value:?})");
		}
		let rounded = "9007199254740993.0"
			.parse::<f64>()
			.expect("valid f64 literal");
		assert_eq!(float::repr_f64(rounded), "9007199254740992.0");
	}

	#[test]
	fn k3_numeric_int_construct_base_zero_accepts_prefix_underscores_and_rejects_legacy_octal() {
		let _guard = init();
		let cases = [
			("  +0b_1010", BigInt::from(10)),
			("0o7_5", BigInt::from(61)),
			("0x_Ff", BigInt::from(255)),
			("1_234_567", BigInt::from(1_234_567)),
		];

		for (text, expected) in cases {
			let args = [str_object(text), unsafe { crate::abi::pon_const_int(0) }];
			let result = int::construct_from_args(&args);
			assert_bigint_object(result, expected);
		}

		let invalid_args = [str_object("010"), unsafe { crate::abi::pon_const_int(0) }];
		assert!(int::construct_from_args(&invalid_args).is_null());
		pon_err_clear();
	}

	#[test]
	fn k3_numeric_int_construct_from_float_truncates_toward_zero_without_i64_limit() {
		let _guard = init();
		let cases = [
			(3.9, BigInt::from(3)),
			(-3.9, BigInt::from(-3)),
			(2.0_f64.powi(63), BigInt::one() << 63_usize),
		];

		for (value, expected) in cases {
			let args = [float::from_f64(value)];
			let result = int::construct_from_args(&args);
			assert_bigint_object(result, expected);
		}
	}

	#[test]
	fn k3_numeric_complex_constructor_and_repr_preserve_nan_inf_and_negative_zero_canaries() {
		let _guard = init();

		let parsed = complex_::construct_from_args(&[str_object("nan+infj")]);
		assert!(!parsed.is_null());
		let (real, imag) = unsafe { complex_::to_f64s(parsed) }.expect("complex object");
		assert!(real.is_nan());
		assert_eq!(imag, f64::INFINITY);
		assert_eq!(complex_::repr_complex(real, imag), "(nan+infj)");

		let negative_zero = complex_::construct_from_args(&[str_object("-0-0j")]);
		let (real, imag) = unsafe { complex_::to_f64s(negative_zero) }.expect("complex object");
		assert!(real.is_sign_negative());
		assert!(imag.is_sign_negative());
		assert_eq!(complex_::repr_complex(real, imag), "(-0-0j)");

		assert_eq!(complex_::repr_complex(-0.0, 0.0), "(-0+0j)");
		assert_eq!(complex_::repr_complex(0.0, -0.0), "-0j");
	}

	#[test]
	fn k3_numeric_divmod_objects_returns_exact_quotient_and_remainder_for_huge_ints() {
		let _guard = init();
		let left = (BigInt::one() << 130_usize) + BigInt::from(123);
		let right = (BigInt::one() << 65_usize) - BigInt::from(1);
		let result = divmod_objects(int::from_bigint(left), int::from_bigint(right));

		assert!(!result.is_null());
		assert!(unsafe { int::type_name_is(result, "tuple") });
		let tuple = unsafe { &*result.cast::<crate::types::tuple::PyTuple>() };
		let items = unsafe { tuple.as_slice() };
		assert_eq!(items.len(), 2);
		assert_eq!(unsafe { int::to_bigint(items[0]) }, Some(parse_bigint("36893488147419103233")));
		assert_eq!(unsafe { int::to_bigint(items[1]) }, Some(BigInt::from(124)));
	}

	#[test]
	fn pow_keeps_large_ints_exact() {
		unsafe {
			let _guard = init();
			let result = pon_binary_op(
				BINARY_POW,
				crate::abi::pon_const_int(2),
				crate::abi::pon_const_int(1000),
				ptr::null_mut(),
			);

			assert!(!result.is_null());
			assert_eq!(int::to_bigint(result), Some(BigInt::one() << 1000_usize));
		}
	}

	#[test]
	fn floor_division_and_modulo_follow_python_sign_rules() {
		unsafe {
			let _guard = init();
			let left = crate::abi::pon_const_int(-7);
			let right = crate::abi::pon_const_int(2);

			let div = pon_binary_op(BINARY_FLOORDIV, left, right, ptr::null_mut());
			let modulo = pon_binary_op(BINARY_MOD, left, right, ptr::null_mut());

			assert_eq!(int::to_bigint(div), Some(BigInt::from(-4)));
			assert_eq!(int::to_bigint(modulo), Some(BigInt::from(1)));
		}
	}

	#[test]
	fn bool_is_distinct_but_numeric() {
		unsafe {
			let _guard = init();
			let truth = pon_const_bool(1);
			assert!(bool_::is_exact_bool(truth));
			assert!(!int::is_exact_int(truth));

			let sum = pon_binary_op(BINARY_ADD, truth, crate::abi::pon_const_int(1), ptr::null_mut());
			assert_eq!(int::to_bigint(sum), Some(BigInt::from(2)));
		}
	}

	#[test]
	fn unsupported_numeric_operation_raises_type_error() {
		unsafe {
			let _guard = init();
			let result = pon_binary_op(
				BINARY_MATMUL,
				crate::abi::pon_const_int(1),
				crate::abi::pon_const_int(2),
				ptr::null_mut(),
			);

			assert!(result.is_null());
		}
	}
}
