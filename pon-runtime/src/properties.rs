//! Property-based tests of the core containers and integers, each against a
//! simple model.

use std::ptr;

use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};
use proptest::{collection::vec, option, prelude::*, sample};

use crate::{
	abi::{
		map::{pon_build_map, pon_build_set, pon_subscript_set},
		number::{pon_binary_op, pon_unary_op},
		object::{pon_rich_compare, pon_subscript_get},
		pon_const_str, pon_none, pon_runtime_init,
		seq::{pon_build_list, pon_build_slice, sequence_to_vec},
	},
	abstract_op::*,
	object::PyObject,
	tag,
	thread_state::{pon_err_clear, pon_err_occurred, test_state_lock},
	types::{bool_, dict, float, int, set_},
};

type Object = *mut PyObject;

fn start() -> std::sync::MutexGuard<'static, ()> {
	let guard = test_state_lock();
	assert_eq!(unsafe { pon_runtime_init() }, 0);
	pon_err_clear();
	guard
}

/// The result of a call that raised is `None`. The error is cleared.
fn returned(result: Object) -> Option<Object> {
	assert_eq!(result.is_null(), pon_err_occurred(), "NULL and an error go together");
	pon_err_clear();
	(!result.is_null()).then_some(result)
}

fn number(object: Object) -> BigInt {
	unsafe { int::to_bigint_including_bool(object) }.expect("an int")
}

/// Integers around the limits of the tagged and machine representations.
fn integer() -> impl Strategy<Value = BigInt> {
	let near_power = (0u32..140, -2i64..3, any::<bool>()).prop_map(|(bits, delta, negative)| {
		let value = (BigInt::one() << bits) + delta;
		if negative { -value } else { value }
	});
	let limit = sample::select(vec![i64::MIN, i64::MIN + 1, i64::MAX, 1 << 62, -(1 << 62) - 1]);
	prop_oneof![
		3 => near_power,
		1 => limit.prop_map(BigInt::from),
		2 => (-40i64..40).prop_map(BigInt::from),
		1 => vec(any::<u8>(), 0..40).prop_map(|bytes| BigInt::from_signed_bytes_le(&bytes)),
	]
}

// ---------------------------------------------------------------------------
// Dicts and sets

/// Equal keys of several types, and distinct keys with equal hashes.
#[derive(Clone, Debug)]
enum Key {
	Int(i64),
	Float(i64),
	Bool(bool),
	/// Hashes like the small number, but differs from it.
	Colliding(i64),
	Str(String),
}

impl Key {
	fn object(&self) -> Object {
		match self {
			Self::Int(value) => int::from_i64(*value),
			Self::Float(value) => float::from_f64(*value as f64),
			Self::Bool(value) => bool_::from_bool(*value),
			Self::Colliding(value) => int::from_i64(value + ((1 << 61) - 1)),
			Self::Str(text) => unsafe { pon_const_str(text.as_ptr(), text.len()) },
		}
	}

	/// Equal exactly for keys that Python considers equal.
	fn identity(&self) -> Result<i64, &str> {
		match self {
			Self::Int(value) | Self::Float(value) => Ok(*value),
			Self::Bool(value) => Ok(i64::from(*value)),
			Self::Colliding(value) => Ok(value + ((1 << 61) - 1)),
			Self::Str(text) => Err(text),
		}
	}

	fn same(&self, other: &Self) -> bool {
		self.identity() == other.identity()
	}
}

fn key() -> impl Strategy<Value = Key> {
	prop_oneof![
		4 => (0i64..12).prop_map(Key::Int),
		2 => (0i64..12).prop_map(Key::Float),
		1 => any::<bool>().prop_map(Key::Bool),
		3 => (0i64..12).prop_map(Key::Colliding),
		2 => "[ab]{0,2}".prop_map(Key::Str),
	]
}

#[derive(Clone, Debug)]
enum DictStep {
	Insert(Key),
	SetDefault(Key),
	Get(Key),
	Remove(Key),
	PopLast,
	Clear,
}

fn dict_step() -> impl Strategy<Value = DictStep> {
	prop_oneof![
		8 => key().prop_map(DictStep::Insert),
		3 => key().prop_map(DictStep::SetDefault),
		4 => key().prop_map(DictStep::Get),
		6 => key().prop_map(DictStep::Remove),
		2 => Just(DictStep::PopLast),
		1 => Just(DictStep::Clear),
	]
}

#[derive(Clone, Debug)]
enum SetStep {
	Add(Key),
	Contains(Key),
	Remove(Key),
	Pop,
	Clear,
}

fn set_step() -> impl Strategy<Value = SetStep> {
	prop_oneof![
		8 => key().prop_map(SetStep::Add),
		4 => key().prop_map(SetStep::Contains),
		6 => key().prop_map(SetStep::Remove),
		2 => Just(SetStep::Pop),
		1 => Just(SetStep::Clear),
	]
}

proptest! {
	/// Dicts keep insertion order and the first of several equal keys.
	#[test]
	fn dicts_match_a_list_of_pairs(steps in vec(dict_step(), 0..80)) {
		let _guard = start();
		let object = unsafe { pon_build_map(ptr::null_mut(), 0) };
		let mut model: Vec<(Key, Object, Object)> = Vec::new();
		for (number, step) in steps.into_iter().enumerate() {
			let value = int::from_i64(number as i64);
			let find = |model: &[(Key, Object, Object)], key: &Key| {
				model.iter().position(|(other, ..)| other.same(key))
			};
			match step {
				DictStep::Insert(key) => {
					let key_object = key.object();
					unsafe { dict::dict_insert(object, key_object, value) }.unwrap();
					match find(&model, &key) {
						Some(index) => model[index].2 = value,
						None => model.push((key, key_object, value)),
					}
				},
				DictStep::SetDefault(key) => {
					let key_object = key.object();
					let result = unsafe { dict::dict_setdefault(object, key_object, value) }.unwrap();
					match find(&model, &key) {
						Some(index) => prop_assert_eq!(result, (model[index].2, false)),
						None => {
							prop_assert_eq!(result, (value, true));
							model.push((key, key_object, value));
						},
					}
				},
				DictStep::Get(key) => {
					let found = unsafe { dict::dict_get(object, key.object()) }.unwrap();
					prop_assert_eq!(found, find(&model, &key).map(|index| model[index].2));
				},
				DictStep::Remove(key) => {
					let removed = unsafe { dict::dict_remove(object, key.object()) }.unwrap();
					let expected = find(&model, &key).map(|index| model.remove(index).2);
					prop_assert_eq!(removed, expected);
				},
				DictStep::PopLast => {
					let popped = unsafe { dict::dict_pop_last(object) }.unwrap();
					prop_assert_eq!(popped, model.pop().map(|(_, key, value)| (key, value)));
				},
				DictStep::Clear => {
					unsafe { dict::dict_clear(object) }.unwrap();
					model.clear();
				},
			}
			let entries = unsafe { dict::dict_entries_snapshot(object) }.unwrap();
			let entries: Vec<_> = entries.iter().map(|entry| (entry.key, entry.value)).collect();
			let expected: Vec<_> = model.iter().map(|&(_, key, value)| (key, value)).collect();
			prop_assert_eq!(entries, expected);
		}
		prop_assert!(!pon_err_occurred());
	}

	/// Sets keep the first of several equal elements.
	#[test]
	fn sets_match_a_list_of_elements(steps in vec(set_step(), 0..80)) {
		let _guard = start();
		let object = unsafe { pon_build_set(ptr::null_mut(), 0) };
		let mut model: Vec<(Key, Object)> = Vec::new();
		for step in steps {
			match step {
				SetStep::Add(key) => {
					let element = key.object();
					unsafe { set_::set_add(object, element) }.unwrap();
					if !model.iter().any(|(other, _)| other.same(&key)) {
						model.push((key, element));
					}
				},
				SetStep::Contains(key) => {
					let found = unsafe { set_::set_contains(object, key.object()) }.unwrap();
					prop_assert_eq!(found, model.iter().any(|(other, _)| other.same(&key)));
				},
				SetStep::Remove(key) => {
					let removed = unsafe { set_::set_remove(object, key.object()) }.unwrap();
					let index = model.iter().position(|(other, _)| other.same(&key));
					prop_assert_eq!(removed, index.is_some());
					index.map(|index| model.remove(index));
				},
				SetStep::Pop => {
					let popped = unsafe { set_::set_pop(object) }.unwrap();
					prop_assert_eq!(popped.is_none(), model.is_empty());
					if let Some(popped) = popped {
						let index = model.iter().position(|&(_, element)| element == popped);
						prop_assert!(index.is_some(), "popped an element that was not in the set");
						model.remove(index.unwrap());
					}
				},
				SetStep::Clear => {
					unsafe { set_::set_clear(object) }.unwrap();
					model.clear();
				},
			}
			let mut elements = unsafe { set_::entries_snapshot(object) }.unwrap().to_vec();
			let mut expected: Vec<_> = model.iter().map(|&(_, element)| element).collect();
			elements.sort();
			expected.sort();
			prop_assert_eq!(elements, expected);
		}
		prop_assert!(!pon_err_occurred());
	}
}

// ---------------------------------------------------------------------------
// List slices

fn slice_bound() -> impl Strategy<Value = Option<i64>> {
	option::weighted(0.8, prop_oneof![
		8 => -14i64..15,
		1 => prop_oneof![Just(i64::MIN), Just(i64::MAX), Just(i64::MIN + 1), Just(1 << 62)],
	])
}

/// The indices a slice selects, from the definition in the language reference.
fn selected(len: usize, start: Option<i64>, stop: Option<i64>, step: i64) -> Vec<usize> {
	let len = len as i128;
	let step = i128::from(step);
	let (low, high) = if step > 0 { (0, len) } else { (-1, len - 1) };
	let clamp = |bound: Option<i64>, default: i128| {
		bound.map_or(default, |bound| {
			let bound = i128::from(bound);
			(if bound < 0 { bound + len } else { bound }).clamp(low, high)
		})
	};
	let (first, last) = if step > 0 { (low, high) } else { (high, low) };
	let (mut index, stop) = (clamp(start, first), clamp(stop, last));
	let mut indices = Vec::new();
	while if step > 0 { index < stop } else { index > stop } {
		indices.push(index as usize);
		index += step;
	}
	indices
}

fn list(values: &[Object]) -> Object {
	unsafe { pon_build_list(values.to_vec().as_mut_ptr(), values.len()) }
}

fn slice(start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> Object {
	let bound = |bound: Option<i64>| bound.map_or_else(|| unsafe { pon_none() }, int::from_i64);
	unsafe { pon_build_slice(bound(start), bound(stop), bound(step)) }
}

fn numbers(from: i64, count: usize) -> Vec<Object> {
	(from..).take(count).map(int::from_i64).collect()
}

proptest! {
	#[test]
	fn list_slices_match_the_language_reference(
		len in 0usize..12,
		start_at in slice_bound(),
		stop in slice_bound(),
		step in slice_bound(),
		new_len in 0usize..12,
	) {
		let _guard = start();
		let old = numbers(0, len);
		let new = numbers(100, new_len);
		let key = slice(start_at, stop, step);
		let indices = match step {
			Some(0) => None,
			step => Some(selected(len, start_at, stop, step.unwrap_or(1))),
		};

		let object = list(&old);
		let got = returned(unsafe { pon_subscript_get(object, key, ptr::null_mut()) });
		let expected = indices.as_ref().map(|indices| {
			indices.iter().map(|&index| old[index]).collect::<Vec<_>>()
		});
		prop_assert_eq!(got.map(|list| sequence_to_vec(list).unwrap().to_vec()), expected);

		let assigned = returned(unsafe { pon_subscript_set(object, key, list(&new)) });
		let expected = indices.as_ref().and_then(|indices| {
			let mut items = old.clone();
			if matches!(step, None | Some(1)) {
				let at = indices.first().copied().unwrap_or_else(|| {
					// An empty slice inserts where it starts.
					start_at.map_or(0, |start| {
						let start = i128::from(start);
						let start = if start < 0 { start + len as i128 } else { start };
						start.clamp(0, len as i128) as usize
					})
				});
				items.splice(at..at + indices.len(), new.iter().copied());
			} else if indices.len() == new.len() {
				for (&index, &value) in indices.iter().zip(&new) {
					items[index] = value;
				}
			} else {
				return None;
			}
			Some(items)
		});
		prop_assert_eq!(assigned.is_some(), expected.is_some());
		let items = sequence_to_vec(object).unwrap().to_vec();
		prop_assert_eq!(items, expected.unwrap_or_else(|| old.clone()));

		let object = list(&old);
		let deleted = returned(unsafe { subscript_del(object, key) });
		prop_assert_eq!(deleted.is_some(), indices.is_some());
		let mut expected = old;
		let mut indices = indices.unwrap_or_default();
		indices.sort_unstable();
		for index in indices.into_iter().rev() {
			expected.remove(index);
		}
		prop_assert_eq!(sequence_to_vec(object).unwrap().to_vec(), expected);
	}
}

// ---------------------------------------------------------------------------
// Integers

proptest! {
	#[test]
	fn small_integers_survive_tagging(value in integer()) {
		if let Some(value) = value.to_i64()
			&& let Some(tagged) = tag::try_tag_small_int(value)
		{
			prop_assert!(tag::is_small_int(tagged) && !tag::is_heap(tagged));
			prop_assert_eq!(tag::untag_small_int(tagged), value);
		}
	}

	#[test]
	fn integer_arithmetic_matches_big_integers(a in integer(), b in integer(), shift in 0u32..200) {
		let _guard = start();
		// Random numbers are hardly ever equal, and `i64::MIN // -1` overflows.
		for b in [b, a.clone(), BigInt::from(-1)] {
			let (left, right) = (int::from_bigint(a.clone()), int::from_bigint(b.clone()));
			let binary = |op: u8, right: Object| {
				returned(unsafe { pon_binary_op(op, left, right, ptr::null_mut()) }).map(number)
			};
			prop_assert_eq!(number(left), a.clone());
			prop_assert_eq!(binary(BINARY_ADD, right), Some(&a + &b));
			prop_assert_eq!(binary(BINARY_SUB, right), Some(&a - &b));
			prop_assert_eq!(binary(BINARY_MUL, right), Some(&a * &b));
			prop_assert_eq!(binary(BINARY_AND, right), Some(&a & &b));
			prop_assert_eq!(binary(BINARY_OR, right), Some(&a | &b));
			prop_assert_eq!(binary(BINARY_XOR, right), Some(&a ^ &b));
			let divisible = !b.is_zero();
			prop_assert_eq!(binary(BINARY_FLOORDIV, right), divisible.then(|| a.div_floor(&b)));
			prop_assert_eq!(binary(BINARY_MOD, right), divisible.then(|| a.mod_floor(&b)));
			let count = int::from_i64(i64::from(shift));
			prop_assert_eq!(binary(BINARY_LSHIFT, count), Some(&a << shift));
			prop_assert_eq!(binary(BINARY_RSHIFT, count), Some(a.div_floor(&(BigInt::one() << shift))));

			let unary = |op: u8| returned(unsafe { pon_unary_op(op, left, ptr::null_mut()) }).map(number);
			prop_assert_eq!(unary(UNARY_NEG), Some(-&a));
			prop_assert_eq!(unary(UNARY_INVERT), Some(-&a - 1));

			for (op, expected) in [
				(RICH_LT, a < b),
				(RICH_LE, a <= b),
				(RICH_EQ, a == b),
				(RICH_NE, a != b),
				(RICH_GT, a > b),
				(RICH_GE, a >= b),
			] {
				let result = returned(unsafe { pon_rich_compare(op, left, right, ptr::null_mut()) });
				prop_assert_eq!(result, Some(bool_::from_bool(expected)));
			}
		}
	}

	/// Python defines the hash as the value modulo a Mersenne prime.
	#[test]
	fn integer_hashes_follow_the_definition(value in integer()) {
		let modulus: BigInt = (BigInt::one() << 61) - 1;
		let hash: BigInt = value.abs() % modulus;
		let hash = if value.sign() == Sign::Minus { -hash } else { hash };
		let expected = if hash == BigInt::from(-1) { BigInt::from(-2) } else { hash };
		prop_assert_eq!(BigInt::from(int::hash_bigint(&value)), expected);
	}
}
