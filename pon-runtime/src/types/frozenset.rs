//! Frozen set implementation.

use core::{
	mem::{offset_of, size_of},
	ptr,
};
use std::sync::{LazyLock, OnceLock};

use crate::{
	object::{PyNumberMethods, PyObject, PyObjectHeader, PySequenceMethods, PyType},
	rooted::Rooted,
	types::{
		dict::type_name,
		set_::{Elements, bucket_table, table_position},
	},
};

/// Boxed immutable Python `frozenset`.
#[repr(C)]
#[derive(Debug)]
pub struct PyFrozenSet {
	/// Common object header; this field must remain first.
	pub ob_base:       PyObjectHeader,
	/// Unique elements in insertion order.
	pub entries:       Vec<*mut PyObject>,
	/// The hash of each entry, from when it was added.
	pub hashes:        Vec<isize>,
	/// Open-addressed element index table, built by the first lookup. Buckets
	/// store indexes into `entries`.
	pub buckets:       OnceLock<Vec<Option<usize>>>,
	/// Cached hash. Valid only when `hash_computed` is true.
	pub hash:          isize,
	/// Whether `hash` contains a computed value.
	pub hash_computed: bool,
}

/// Builds the runtime type object for frozensets.
#[must_use]
pub fn frozenset_type(type_type: *const PyType) -> *mut PyType {
	static TYPE: LazyLock<usize> = LazyLock::new(|| {
		let mut sequence = PySequenceMethods::EMPTY;
		sequence.sq_length = Some(frozenset_len_slot);
		sequence.sq_contains = Some(frozenset_contains_slot);

		let mut number = PyNumberMethods::EMPTY;
		number.nb_or = Some(frozenset_union_slot);
		number.nb_and = Some(frozenset_intersection_slot);
		number.nb_xor = Some(frozenset_symmetric_difference_slot);
		number.nb_subtract = Some(frozenset_difference_slot);
		let mut ty = PyType::new(ptr::null(), "frozenset", size_of::<PyFrozenSet>());
		// CPython MRO parity: `frozenset` derives `object` (see `set_type`).
		ty.tp_base =
			crate::native::builtins_mod::builtin_native_type("object").unwrap_or(ptr::null_mut());
		ty.tp_hash = Some(frozenset_hash_slot);
		ty.tp_as_sequence = Box::into_raw(Box::new(sequence));
		ty.tp_as_number = Box::into_raw(Box::new(number));
		ty.tp_iter = Some(frozenset_iter_slot);
		ty.tp_richcmp = Some(crate::types::set_::set_richcmp_slot);
		ty.tp_getattro = Some(frozenset_getattro_slot);
		let ty = Box::into_raw(Box::new(ty));
		// See `set_type`: registration lets MRO lookups reach `object`.
		crate::sync::register_namespaced_type(ty);
		ty as usize
	});
	let ty = *TYPE as *mut PyType;
	unsafe { install_type_type(ty, type_type) };
	ty
}

/// Traces frozenset elements.
pub unsafe extern "C" fn trace_frozenset(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	let set = unsafe { &*object.cast::<PyFrozenSet>() };
	for value in &set.entries {
		if !value.is_null() {
			visitor((*value).cast::<u8>());
		}
	}
}

/// Drops frozenset-owned Rust storage.
pub unsafe extern "C" fn finalize_frozenset(object: *mut u8) {
	if object.is_null() {
		return;
	}
	let set = unsafe { &mut *object.cast::<PyFrozenSet>() };
	unsafe { ptr::drop_in_place(ptr::addr_of_mut!(set.entries)) };
	unsafe { ptr::drop_in_place(ptr::addr_of_mut!(set.buckets)) };
	unsafe { ptr::drop_in_place(ptr::addr_of_mut!(set.hashes)) };
}

/// Initializes a freshly allocated frozenset. Runs no Python code, so it is
/// usable under the runtime lock.
pub unsafe fn init_frozenset(ptr: *mut PyFrozenSet, ob_type: *const PyType, elements: Elements) {
	let (entries, hashes) = elements.into_parts();
	unsafe {
		ptr::write(ptr, PyFrozenSet {
			ob_base: PyObjectHeader::new(ob_type),
			entries,
			hashes,
			buckets: OnceLock::new(),
			hash: 0,
			hash_computed: false,
		});
	}
}

/// Returns whether `object` is an exact frozenset.
#[must_use]
pub unsafe fn is_frozenset(object: *mut PyObject) -> bool {
	(unsafe { type_name(object) }) == Some("frozenset")
		&& !unsafe { crate::types::set_::is_class_instance(object) }
}

/// Borrows an exact frozenset immutably.
pub unsafe fn frozenset_ref(object: *mut PyObject) -> Result<&'static PyFrozenSet, String> {
	if !unsafe { is_frozenset(object) } {
		return Err("expected frozenset object".to_owned());
	}
	Ok(unsafe { &*object.cast::<PyFrozenSet>() })
}

/// Borrows an exact frozenset mutably.
pub unsafe fn frozenset_mut(object: *mut PyObject) -> Result<&'static mut PyFrozenSet, String> {
	if !unsafe { is_frozenset(object) } {
		return Err("expected frozenset object".to_owned());
	}
	Ok(unsafe { &mut *object.cast::<PyFrozenSet>() })
}

/// Returns a frozenset insertion-order snapshot.
pub unsafe fn entries_snapshot(object: *mut PyObject) -> Result<Rooted<*mut PyObject>, String> {
	Ok(unsafe { frozenset_ref(object)? }.entries.clone().into())
}

/// Returns true when an element equal to `item`, which has `hash`, is present.
pub unsafe fn frozenset_contains(
	object: *mut PyObject,
	item: *mut PyObject,
	hash: isize,
) -> Result<bool, String> {
	let set = unsafe { frozenset_ref(object)? };
	let buckets = set
		.buckets
		.get_or_init(|| bucket_table(&set.hashes, set.hashes.len()));
	let position =
		unsafe { table_position(&set.entries, &set.hashes, buckets, item, hash, |_| true)? };
	Ok(position.is_some())
}

/// The hash of a frozenset whose elements have these `hashes`.
pub(crate) fn hash_of_elements(hashes: &[isize]) -> isize {
	// Order-independent, content-based combiner mirroring CPython's
	// frozenset_hash shape so equal frozensets hash equal regardless of
	// insertion order.
	let mut mixed: usize = 0;
	for &item_hash in hashes {
		mixed ^= shuffle_bits(item_hash as usize);
	}
	mixed ^= hashes.len().wrapping_add(1).wrapping_mul(1_927_868_237);
	mixed ^= (mixed >> 11) ^ (mixed >> 25);
	mixed = mixed.wrapping_mul(69069).wrapping_add(907_133_923);
	let mut hash = mixed as isize;
	if hash == -1 {
		hash = 590_923_713;
	}
	hash
}

/// Returns the cached/computed frozenset hash.
pub unsafe fn frozenset_hash_value(object: *mut PyObject) -> Result<isize, String> {
	let set = unsafe { frozenset_mut(object)? };
	if set.hash_computed {
		return Ok(set.hash);
	}

	let hash = hash_of_elements(&set.hashes);
	set.hash = hash;
	set.hash_computed = true;
	Ok(hash)
}

unsafe extern "C" fn frozenset_len_slot(object: *mut PyObject) -> isize {
	match unsafe { frozenset_ref(object) } {
		Ok(set) => isize::try_from(set.entries.len()).unwrap_or(isize::MAX),
		Err(_) => -1,
	}
}

unsafe extern "C" fn frozenset_contains_slot(
	object: *mut PyObject,
	item: *mut PyObject,
) -> core::ffi::c_int {
	let result = unsafe { crate::types::set_::set_contains(object, item) };
	match result {
		Ok(true) => 1,
		Ok(false) => 0,
		Err(_) => -1,
	}
}

unsafe extern "C" fn frozenset_hash_slot(object: *mut PyObject) -> isize {
	match unsafe { frozenset_hash_value(object) } {
		Ok(hash) => hash,
		Err(_) => -1,
	}
}

/// Disperses element-hash bit patterns before XOR combination (CPython shape).
fn shuffle_bits(hash: usize) -> usize {
	((hash ^ 89_869_747) ^ (hash << 16)).wrapping_mul(3_644_798_167)
}

unsafe extern "C" fn frozenset_getattro_slot(
	object: *mut PyObject,
	name: *mut PyObject,
) -> *mut PyObject {
	let Some(name) = (unsafe { crate::types::type_::unicode_text(name) }) else {
		return crate::abi::return_null_with_error("frozenset attribute name must be str");
	};
	match name {
		"union"
		| "intersection"
		| "difference"
		| "symmetric_difference"
		| "issubset"
		| "issuperset"
		| "isdisjoint"
		| "__contains__"
		| "__iter__"
		| "copy"
		| "__reduce__"
		| "__reduce_ex__" => unsafe { crate::abi::map::pon_set_bound_method(object, name) },
		"__doc__" => unsafe { crate::abi::pon_none() },
		_ => crate::descr::native_instance_surface_attr(object, name),
	}
}

unsafe extern "C" fn frozenset_iter_slot(object: *mut PyObject) -> *mut PyObject {
	unsafe { crate::abi::map::pon_set_iter(object) }
}

unsafe extern "C" fn frozenset_union_slot(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_operator(crate::abi::map::pon_set_union, left, right) }
}

unsafe extern "C" fn frozenset_intersection_slot(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_operator(crate::abi::map::pon_set_intersection, left, right) }
}

unsafe extern "C" fn frozenset_difference_slot(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_operator(crate::abi::map::pon_set_difference, left, right) }
}

unsafe extern "C" fn frozenset_symmetric_difference_slot(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	unsafe {
		crate::abi::map::set_operator(crate::abi::map::pon_set_symmetric_difference, left, right)
	}
}

unsafe fn install_type_type(ty: *mut PyType, type_type: *const PyType) {
	if !ty.is_null() && !type_type.is_null() {
		unsafe { (*ty).ob_base.ob_type = type_type };
	}
}

const _: () = {
	assert!(offset_of!(PyFrozenSet, ob_base) == 0);
};
