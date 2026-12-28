//! Mapping and set helper family namespace.
//!
//! WS-MAP owns concrete dict/set/frozenset helpers. They follow the
//! runtime-wide sentinel discipline: object helpers return NULL with a
//! thread-state error and status/predicate helpers return `-1` with a
//! thread-state error.

use core::{ffi::c_int, mem, ptr};
use std::panic::{AssertUnwindSafe, catch_unwind};

use pon_gc::{GcTypeInfo, TypeId};

use crate::{
	object::{PyObject, PyType, as_object_ptr},
	rooted::Rooted,
	thread_state::pon_err_set,
	types::{
		dict, frozenset, method,
		set_::{self, Elements},
	},
};

/// Mapping/set status helpers return `0` on success and `-1` on error.
pub type MapStatus = i32;

const TYPE_ID_DICT: TypeId = TypeId(101);
const TYPE_ID_DICT_ITER: TypeId = TypeId(102);
const TYPE_ID_DICT_VIEW: TypeId = TypeId(111);
const TYPE_ID_SET: TypeId = TypeId(104);
const TYPE_ID_SET_ITER: TypeId = TypeId(105);
const TYPE_ID_FROZENSET: TypeId = TypeId(106);
/// Heap-class instances embedding dict storage (`PyDictSubclassInstance`).
/// 103 is retired (former `PyDictItem`); 107 avoids any resurrection clash.
pub(crate) const TYPE_ID_DICT_SUBCLASS_INSTANCE: TypeId = TypeId(107);

fn register_map_types(runtime: &super::Runtime) {
	runtime.heap.register_type(TYPE_ID_DICT, GcTypeInfo {
		size:     mem::size_of::<dict::PyDict>(),
		trace:    dict::trace_dict,
		finalize: Some(dict::finalize_dict),
	});
	runtime.heap.register_type(TYPE_ID_DICT_ITER, GcTypeInfo {
		size:     mem::size_of::<dict::PyDictIter>(),
		trace:    dict::trace_dict_iter,
		finalize: None,
	});
	runtime.heap.register_type(TYPE_ID_DICT_VIEW, GcTypeInfo {
		size:     mem::size_of::<dict::PyDictView>(),
		trace:    dict::trace_dict_view,
		finalize: None,
	});
	runtime.heap.register_type(TYPE_ID_SET, GcTypeInfo {
		size:     mem::size_of::<set_::PySet>(),
		trace:    set_::trace_set,
		finalize: Some(set_::finalize_set),
	});
	runtime.heap.register_type(TYPE_ID_SET_ITER, GcTypeInfo {
		size:     mem::size_of::<set_::PySetIter>(),
		trace:    set_::trace_set_iter,
		finalize: None,
	});
	runtime.heap.register_type(TYPE_ID_FROZENSET, GcTypeInfo {
		size:     mem::size_of::<frozenset::PyFrozenSet>(),
		trace:    frozenset::trace_frozenset,
		finalize: Some(frozenset::finalize_frozenset),
	});
	runtime
		.heap
		.register_type(TYPE_ID_DICT_SUBCLASS_INSTANCE, GcTypeInfo {
			size:     mem::size_of::<dict::PyDictSubclassInstance>(),
			trace:    dict::trace_dict_subclass_instance,
			finalize: Some(dict::finalize_dict_subclass_instance),
		});
}

fn ensure_runtime_for_map() -> Result<(), String> {
	super::ensure_runtime_initialized()
}

pub(crate) fn null_error(message: impl Into<String>) -> *mut PyObject {
	let message = message.into();
	if super::exc::pending_exception_object().is_some() {
		return ptr::null_mut();
	}
	// Hash failures and iterable coercion failures must surface as catchable
	// TypeError objects, not opaque diagnostics.
	if message.starts_with("unhashable type")
		|| message.starts_with("cannot use '")
		|| message.ends_with(" object is not iterable")
	{
		return unsafe { super::exc::pon_raise_type_error(message.as_ptr(), message.len()) };
	}
	super::return_null_with_error(message)
}

/// Typed `TypeError` for dict/set method arity and keyword-shape misuse
/// (CPython `except TypeError:` must fire) — unless a live boxed exception
/// is already pending, which stays authoritative.
fn raise_map_type_error(message: impl AsRef<str>) -> *mut PyObject {
	if super::exc::pending_exception_object().is_some() {
		return ptr::null_mut();
	}
	super::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::TypeError, message.as_ref())
}

fn duplicate_keyword_error(key: *mut PyObject) -> *mut PyObject {
	// Str subclasses are valid keywords; only non-strings mis-shape the call.
	let Some(name) = (unsafe { crate::types::type_::unicode_text(key) }) else {
		return raise_map_type_error("keywords must be strings");
	};
	raise_map_type_error(format!("got multiple values for keyword argument '{name}'"))
}

fn status_error(message: impl Into<String>) -> c_int {
	let _ = null_error(message);
	-1
}

fn raise_key_error(key: *mut PyObject) -> *mut PyObject {
	unsafe { super::exc::pon_raise_key_error(key) }
}

fn raise_stop_iteration() -> *mut PyObject {
	unsafe { super::exc::pon_raise_stop_iteration(ptr::null_mut()) }
}

fn alloc_dict(runtime: &super::Runtime, capacity: usize) -> *mut PyObject {
	register_map_types(runtime);
	let object = runtime
		.heap
		.alloc(mem::size_of::<dict::PyDict>(), TYPE_ID_DICT)
		.cast::<dict::PyDict>();
	unsafe { dict::init_dict(object, dict::dict_type(runtime._type_type), capacity) };
	as_object_ptr(object)
}

fn alloc_dict_iter(
	runtime: &super::Runtime,
	source: *mut PyObject,
	kind: dict::DictIterKind,
) -> *mut PyObject {
	register_map_types(runtime);
	let object = runtime
		.heap
		.alloc(mem::size_of::<dict::PyDictIter>(), TYPE_ID_DICT_ITER)
		.cast::<dict::PyDictIter>();
	unsafe { dict::init_dict_iter(object, dict::dict_iter_type(runtime._type_type), source, kind) };
	as_object_ptr(object)
}

fn alloc_dict_view(
	runtime: &super::Runtime,
	source: *mut PyObject,
	kind: dict::DictIterKind,
) -> *mut PyObject {
	register_map_types(runtime);
	let object = runtime
		.heap
		.alloc(mem::size_of::<dict::PyDictView>(), TYPE_ID_DICT_VIEW)
		.cast::<dict::PyDictView>();
	unsafe {
		dict::init_dict_view(object, dict::dict_view_type(runtime._type_type, kind), source, kind)
	};
	as_object_ptr(object)
}

fn alloc_set(runtime: &super::Runtime, capacity: usize) -> *mut PyObject {
	register_map_types(runtime);
	let object = runtime
		.heap
		.alloc(mem::size_of::<set_::PySet>(), TYPE_ID_SET)
		.cast::<set_::PySet>();
	unsafe { set_::init_set(object, set_::set_type(runtime._type_type), capacity) };
	as_object_ptr(object)
}

/// The elements of a set or frozenset and its version. The caller holds its
/// critical section.
unsafe fn set_contents<'a>(set: *mut PyObject) -> (&'a [*mut PyObject], u64) {
	unsafe {
		if let Ok(set) = set_::set_ref(set) {
			(&set.entries, set.version)
		} else if let Ok(set) = frozenset::frozenset_ref(set) {
			(&set.entries, 0)
		} else {
			(&[], 0)
		}
	}
}

/// An iterator over `source`, which has `len` elements.
fn alloc_set_iter(runtime: &super::Runtime, source: *mut PyObject, len: usize) -> *mut PyObject {
	register_map_types(runtime);
	let object = runtime
		.heap
		.alloc(mem::size_of::<set_::PySetIter>(), TYPE_ID_SET_ITER)
		.cast::<set_::PySetIter>();
	unsafe { set_::init_set_iter(object, set_::set_iter_type(runtime._type_type), source, len) };
	as_object_ptr(object)
}

fn alloc_frozenset(runtime: &super::Runtime, elements: Elements) -> *mut PyObject {
	register_map_types(runtime);
	let object = runtime
		.heap
		.alloc(mem::size_of::<frozenset::PyFrozenSet>(), TYPE_ID_FROZENSET)
		.cast::<frozenset::PyFrozenSet>();
	unsafe {
		frozenset::init_frozenset(object, frozenset::frozenset_type(runtime._type_type), elements)
	};
	as_object_ptr(object)
}

/// A frozenset with the elements of `set`, all from one moment.
pub(crate) fn frozen_copy(set: *mut PyObject) -> *mut PyObject {
	let elements = match unsafe { Elements::of_set(set) } {
		Ok(elements) => elements,
		Err(_) => return set,
	};
	super::with_runtime(|runtime| alloc_frozenset(runtime, elements)).unwrap_or(set)
}

/// `set(source)` or, if `frozen`, `frozenset(source)` for a set, a frozenset or
/// an exact dict. Returns `None` for anything else.
pub(crate) fn set_from_hashed(source: *mut PyObject, frozen: bool) -> Option<*mut PyObject> {
	if let Some(set) = set_argument(source) {
		return Some(copy_set(set, frozen));
	}
	Some(match hashed_elements(source)?.and_then(|keys| unsafe { keys.into_distinct() }) {
		Ok(elements) => build_set(frozen, elements),
		Err(message) => null_error(message),
	})
}

fn copy_set(source: *mut PyObject, frozen: bool) -> *mut PyObject {
	match unsafe { Elements::of_set(source) } {
		Ok(elements) => build_set(frozen, elements),
		Err(message) => null_error(message),
	}
}

fn none_object(runtime: &super::Runtime) -> *mut PyObject {
	as_object_ptr(runtime.none)
}

/// A new frozenset if `frozen`, otherwise a new set.
pub(crate) fn build_set(frozen: bool, elements: Elements) -> *mut PyObject {
	super::with_runtime(|runtime| {
		if frozen {
			return alloc_frozenset(runtime, elements);
		}
		let set = alloc_set(runtime, 0);
		// SAFETY: The freshly allocated object is an exact set.
		unsafe { set_::replace_elements(set, elements).expect("fresh set") };
		set
	})
	.unwrap_or_else(|| null_error("runtime is not initialized"))
}

unsafe fn object_array<'a>(
	items: *mut *mut PyObject,
	count: usize,
) -> Result<&'a [*mut PyObject], String> {
	if items.is_null() && count != 0 {
		return Err("object array pointer is NULL".to_owned());
	}
	Ok(if count == 0 {
		&[]
	} else {
		unsafe { core::slice::from_raw_parts(items, count) }
	})
}

/// Builds an insertion-ordered dict from `pair_count` key/value pairs stored as
/// `[key0, value0, key1, value1, ...]`.
///
/// DEADLOCK CONTRACT: key hashing and duplicate-key equality dispatch
/// Python-level `__hash__`/`__eq__` hooks, and user code re-enters runtime
/// helpers that take the runtime mutex.  The entries are therefore pre-hashed
/// and pre-deduplicated BEFORE `with_runtime`; the lock scope only allocates
/// and bulk-fills storage (no Python dispatch, no re-entry).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_build_map(
	items: *mut *mut PyObject,
	pair_count: usize,
) -> *mut PyObject {
	super::catch_object_helper(|| {
		if let Err(message) = ensure_runtime_for_map() {
			return null_error(message);
		}
		let Some(array_len) = pair_count.checked_mul(2) else {
			return null_error("dict item count overflow");
		};
		let pairs = match unsafe { object_array(items, array_len) } {
			Ok(pairs) => pairs,
			Err(message) => return null_error(message),
		};
		let _pairs_guard = super::scoped_roots(&pairs as *const _);
		let mut entries: Vec<dict::DictEntry> = Vec::with_capacity(pair_count);
		for pair in pairs.chunks_exact(2) {
			if let Err(message) =
				unsafe { dict::collect_prehashed_entry(&mut entries, pair[0], pair[1]) }
			{
				return null_error(message);
			}
		}
		let result: Option<Result<*mut PyObject, String>> = super::with_runtime(|runtime| {
			let dict_obj = alloc_dict(runtime, entries.len());
			unsafe { dict::dict_fill_prehashed(dict_obj, &entries)? };
			Ok(dict_obj)
		});
		match result {
			Some(Ok(object)) => object,
			Some(Err(message)) => null_error(message),
			None => null_error("runtime is not initialized"),
		}
	})
}

/// Builds a mutable set from `count` elements.
///
/// Same deadlock contract as [`pon_build_map`]: element hashing and dedup
/// equality run BEFORE `with_runtime`; the lock scope allocates and fills
/// storage from the pre-computed hashes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_build_set(items: *mut *mut PyObject, count: usize) -> *mut PyObject {
	super::catch_object_helper(|| {
		if let Err(message) = ensure_runtime_for_map() {
			return null_error(message);
		}
		let values = match unsafe { object_array(items, count) } {
			Ok(values) => values,
			Err(message) => return null_error(message),
		};
		let _values_guard = super::scoped_roots(&values as *const _);
		match unsafe { Elements::distinct(values) } {
			Ok(elements) => build_set(false, elements),
			Err(message) => null_error(message),
		}
	})
}

/// Builds a frozenset from `count` elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_build_frozenset(
	items: *mut *mut PyObject,
	count: usize,
) -> *mut PyObject {
	super::catch_object_helper(|| {
		if let Err(message) = ensure_runtime_for_map() {
			return null_error(message);
		}
		let values = match unsafe { object_array(items, count) } {
			Ok(values) => values,
			Err(message) => return null_error(message),
		};
		let _values_guard = super::scoped_roots(&values as *const _);
		match unsafe { Elements::distinct(values) } {
			Ok(elements) => build_set(true, elements),
			Err(message) => null_error(message),
		}
	})
}

/// Inserts a key/value pair into a dict and returns the dict.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_map_insert(
	map: *mut PyObject,
	key: *mut PyObject,
	value: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(map, key, value);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section(map);
		match unsafe { dict::dict_insert(map, key, value) } {
			Ok(()) => map,
			Err(message) => null_error(message),
		}
	})
}

/// Status form used by mapping slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_set_item_status(
	map: *mut PyObject,
	key: *mut PyObject,
	value: *mut PyObject,
) -> c_int {
	crate::untag_prelude!(err = -1; map, key, value);
	super::catch_status_helper(|| {
		let _guard = crate::sync::begin_critical_section(map);
		match unsafe { dict::dict_insert(map, key, value) } {
			Ok(()) => {
				crate::dynexec::sync_globals_dict_set(map, key, value);
				0
			},
			Err(message) => status_error(message),
		}
	})
}

/// Fetches `map[key]`, raising KeyError on a miss.
///
/// CPython `dict_subscript` parity: a miss on a dict-SUBCLASS instance
/// consults the type's `__missing__` hook (MRO lookup, exact dicts never
/// pay for it) before raising KeyError — the seam `defaultdict` and
/// `Counter.__getitem__`-style classes rely on.  The hook re-enters Python,
/// so the storage probe's critical section is scoped to release first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_get_item(
	map: *mut PyObject,
	key: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(map, key);
	super::catch_object_helper(|| {
		{
			let _guard = crate::sync::begin_critical_section(map);
			match unsafe { dict::dict_get(map, key) } {
				Ok(Some(value)) => return value,
				Ok(None) => {},
				Err(message) => return null_error(message),
			}
		}
		if unsafe { dict::is_dict_subclass_instance(map) } {
			let ty = unsafe { (*map).ob_type.cast_mut() };
			let missing =
				unsafe { crate::descr::lookup_in_type(ty, crate::intern::intern("__missing__")) };
			if !missing.is_null() {
				let bound = unsafe { crate::descr::descriptor_get(missing, map, ty) };
				if bound.is_null() {
					return ptr::null_mut();
				}
				return unsafe { crate::descr::call_with_one(bound, key) };
			}
		}
		raise_key_error(key)
	})
}

/// Deletes `map[key]` and returns None.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_subscript_del(
	object: *mut PyObject,
	key: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(object, key);
	super::catch_object_helper(|| {
		if unsafe { dict::is_dict(object) } {
			let _guard = crate::sync::begin_critical_section(object);
			match unsafe { dict::dict_remove(object, key) } {
				Ok(Some(_)) => {
					crate::dynexec::sync_globals_dict_delete(object, key);
					unsafe { super::pon_none() }
				},
				Ok(None) => raise_key_error(key),
				Err(message) => null_error(message),
			}
		} else {
			unsafe { crate::abstract_op::subscript_del(object, key) }
		}
	})
}
/// Stores `object[key] = value` and returns `value`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_subscript_set(
	object: *mut PyObject,
	key: *mut PyObject,
	value: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(object, key, value);
	super::catch_object_helper(|| {
		if unsafe { dict::is_dict(object) } {
			let _guard = crate::sync::begin_critical_section(object);
			match unsafe { dict::dict_insert(object, key, value) } {
				Ok(()) => {
					crate::dynexec::sync_globals_dict_set(object, key, value);
					value
				},
				Err(message) => null_error(message),
			}
		} else {
			if object.is_null() {
				return null_error("subscription receiver is NULL or has no type");
			}
			let ty = unsafe { (*object).ob_type.cast_mut() };
			if let Some(slot) = unsafe {
				(*ty)
					.tp_as_mapping
					.as_ref()
					.and_then(|methods| methods.mp_ass_subscript)
			} {
				if unsafe { slot(object, key, value) } < 0 {
					ptr::null_mut()
				} else {
					value
				}
			} else if let Some(slot) = unsafe {
				(*ty)
					.tp_as_sequence
					.as_ref()
					.and_then(|methods| methods.sq_ass_item)
			} {
				let Some(index) = (unsafe { crate::types::int::to_i64_including_bool(key) }) else {
					return raise_map_type_error("sequence index must be an int");
				};
				let Ok(index) = isize::try_from(index) else {
					return null_error("sequence index is out of range for this platform");
				};
				if unsafe { slot(object, index, value) } < 0 {
					ptr::null_mut()
				} else {
					value
				}
			} else {
				// Python-level `__setitem__` (heap instances, incl. dict
				// subclasses reaching the natives installed in dict's
				// tp_dict; user overrides win by MRO order).  Mirrors the
				// `__delitem__` fallback in `abstract_op::subscript_del`.
				let setitem =
					unsafe { crate::descr::lookup_in_type(ty, crate::intern::intern("__setitem__")) };
				if setitem.is_null() {
					let message =
						format!("'{}' object does not support item assignment", unsafe { (*ty).name() });
					// SAFETY: Raising TypeError follows the NULL-sentinel contract.
					return unsafe { super::exc::pon_raise_type_error(message.as_ptr(), message.len()) };
				}
				let callable = unsafe { crate::descr::descriptor_get(setitem, object, ty) };
				if callable.is_null() {
					return ptr::null_mut();
				}
				let mut argv = [key, value];
				let result = unsafe { super::pon_call(callable, argv.as_mut_ptr(), argv.len()) };
				if result.is_null() {
					return ptr::null_mut();
				}
				value
			}
		}
	})
}
/// Status form used by mapping slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_del_item_status(map: *mut PyObject, key: *mut PyObject) -> c_int {
	crate::untag_prelude!(err = -1; map, key);
	super::catch_status_helper(|| {
		let _guard = crate::sync::begin_critical_section(map);
		match unsafe { dict::dict_remove(map, key) } {
			Ok(Some(_)) => {
				crate::dynexec::sync_globals_dict_delete(map, key);
				0
			},
			Ok(None) => {
				let _ = raise_key_error(key);
				-1
			},
			Err(message) => status_error(message),
		}
	})
}

/// Merges another exact dict into `map` and returns `map`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_merge(map: *mut PyObject, other: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map, other);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section2(map, other);
		match unsafe { dict::dict_merge_exact(map, other) } {
			Ok(()) => map,
			Err(message) => null_error(message),
		}
	})
}

/// Merges exact-dict entries from `other` into `map`, rejecting duplicates for
/// call kwargs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_merge_unique(
	map: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(map, other);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section2(map, other);
		let entries = match unsafe { dict::dict_entries_snapshot(other) } {
			Ok(entries) => entries,
			Err(message) => return null_error(message),
		};
		for entry in entries {
			match unsafe { dict::dict_contains(map, entry.key) } {
				Ok(true) => return duplicate_keyword_error(entry.key),
				Ok(false) => {},
				Err(message) => return null_error(message),
			}
			if let Err(message) = unsafe { dict::dict_insert(map, entry.key, entry.value) } {
				return null_error(message);
			}
		}
		map
	})
}

/// `dict.update` helper: CPython `dict_update_arg` semantics — an exact dict
/// copies storage, a mapping (any `keys()` carrier) merges by key, and any
/// other iterable must yield key/value pairs.  Returns the receiver.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_update(
	map: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(map, other);
	super::catch_object_helper(|| unsafe { crate::types::dict::dict_inplace_union(map, other) })
}

/// `dict.get(key, default=None)` helper.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_get_method(
	map: *mut PyObject,
	key: *mut PyObject,
	default: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(map, key, default);
	super::catch_object_helper(|| {
		let fallback = match super::with_runtime(|runtime| {
			if default.is_null() {
				none_object(runtime)
			} else {
				default
			}
		}) {
			Some(value) => value,
			None => return null_error("runtime is not initialized"),
		};
		match unsafe { dict::dict_get_locked(map, key) } {
			Ok(Some(value)) => value,
			Ok(None) => fallback,
			Err(message) => null_error(message),
		}
	})
}

fn map_method_args<'a>(
	argv: *mut *mut PyObject,
	argc: usize,
	name: &str,
) -> Result<&'a [*mut PyObject], String> {
	if argv.is_null() && argc != 0 {
		return Err(format!("{name} received a NULL argv pointer"));
	}
	Ok(if argc == 0 {
		&[]
	} else {
		unsafe { core::slice::from_raw_parts(argv, argc) }
	})
}

/// Unbound-receiver validation for dict method descriptors reached off the
/// type (`dict.get(x, …)`): CPython raises the mismatch TypeError before the
/// method body runs.  `name` is the bare method name.  Returns the untagged
/// receiver, or the raised NULL sentinel.
fn ensure_dict_method_receiver(
	args: &[*mut PyObject],
	name: &str,
) -> Result<*mut PyObject, *mut PyObject> {
	if args.is_empty() {
		let message = format!("unbound method dict.{name}() needs an argument");
		return Err(unsafe { super::exc::pon_raise_type_error(message.as_ptr(), message.len()) });
	}
	let receiver = crate::tag::untag_arg(args[0]);
	if receiver.is_null() {
		return Err(ptr::null_mut());
	}
	if unsafe { !dict::has_dict_storage(receiver) } {
		let ty = unsafe { dict::type_name(receiver) }.unwrap_or("object");
		let message =
			format!("descriptor '{name}' for 'dict' objects doesn't apply to a '{ty}' object");
		return Err(unsafe { super::exc::pon_raise_type_error(message.as_ptr(), message.len()) });
	}
	Ok(receiver)
}

/// Allocates a heap instance of a dict-derived class: the generic
/// heap-instance prefix plus empty embedded dict storage.
pub(crate) fn alloc_dict_subclass_instance(
	cls: *mut crate::object::PyType,
	instance_dict: *mut crate::types::type_::PyClassDict,
	slots: Vec<crate::types::type_::PySlotValue>,
) -> Result<*mut PyObject, String> {
	super::with_runtime(|runtime| {
		register_map_types(runtime);
		let object = runtime
			.heap
			.alloc(mem::size_of::<dict::PyDictSubclassInstance>(), TYPE_ID_DICT_SUBCLASS_INSTANCE)
			.cast::<dict::PyDictSubclassInstance>();
		unsafe {
			ptr::write(object, dict::PyDictSubclassInstance {
				base:    crate::types::type_::PyHeapInstance {
					ob_base: crate::object::PyObjectHeader::new(cls),
					dict: instance_dict,
					slots,
					weakrefs: ptr::null_mut(),
					finalized: false,
				},
				storage: dict::PyDictStorage { entries: Vec::new(), buckets: Vec::new(), version: 0 },
			});
		}
		Ok(as_object_ptr(object))
	})
	.unwrap_or_else(|| Err("runtime is not initialized".to_owned()))
}

fn map_none() -> *mut PyObject {
	match super::with_runtime(|runtime| none_object(runtime)) {
		Some(none) => none,
		None => null_error("runtime is not initialized"),
	}
}

fn alloc_bound_native_method(
	receiver: *mut PyObject,
	name: &str,
	entry: unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject,
) -> *mut PyObject {
	if let Err(message) = ensure_runtime_for_map() {
		return null_error(message);
	}
	let function = match super::with_runtime(|runtime| {
		super::alloc_function(
			runtime,
			entry as *const () as *const u8,
			crate::builtins::variadic_arity(),
			crate::intern::intern(name),
		)
	}) {
		Some(Ok(function)) => function,
		Some(Err(message)) => return null_error(message),
		None => return null_error("runtime is not initialized"),
	};
	match method::new_bound_method(function, receiver) {
		Ok(bound) => bound.cast::<PyObject>(),
		Err(message) => null_error(message),
	}
}

pub(crate) unsafe extern "C" fn dict_get_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	super::catch_object_helper(|| {
		let args = match map_method_args(argv, argc, "dict.get") {
			Ok(args) => args,
			Err(message) => return null_error(message),
		};
		let receiver = match ensure_dict_method_receiver(args, "get") {
			Ok(receiver) => receiver,
			Err(raised) => return raised,
		};
		if !(args.len() == 2 || args.len() == 3) {
			return raise_map_type_error(format!(
				"dict.get() expected 1 or 2 arguments, got {}",
				args.len().saturating_sub(1)
			));
		}
		let default = args.get(2).copied().unwrap_or(ptr::null_mut());
		unsafe { pon_dict_get_method(receiver, args[1], default) }
	})
}

pub(crate) unsafe extern "C" fn dict_keys_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.keys") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "keys") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"dict.keys() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	unsafe { pon_dict_keys(receiver) }
}

pub(crate) unsafe extern "C" fn dict_values_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.values") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "values") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"dict.values() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	unsafe { pon_dict_values(receiver) }
}

pub(crate) unsafe extern "C" fn dict_items_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.items") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "items") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"dict.items() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	unsafe { pon_dict_items(receiver) }
}

pub(crate) unsafe extern "C" fn dict_copy_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.copy") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "copy") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"dict.copy() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	// CPython `dict.copy`: a shallow EXACT dict, also for subclass receivers.
	let entries = match unsafe { dict::dict_entries_snapshot(receiver) } {
		Ok(entries) => entries,
		Err(message) => return null_error(message),
	};
	match super::with_runtime(|runtime| {
		let copy = alloc_dict(runtime, entries.len());
		unsafe { dict::dict_fill_prehashed(copy, &entries) }.map(|()| copy)
	}) {
		Some(Ok(copy)) => copy,
		Some(Err(message)) => null_error(message),
		None => null_error("runtime is not initialized"),
	}
}

pub(crate) unsafe extern "C" fn dict_setdefault_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.setdefault") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "setdefault") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if !(args.len() == 2 || args.len() == 3) {
		return raise_map_type_error(format!(
			"dict.setdefault() expected 1 or 2 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	let default = args.get(2).copied().unwrap_or(ptr::null_mut());
	unsafe { pon_dict_setdefault(receiver, args[1], default) }
}

pub(crate) unsafe extern "C" fn dict_pop_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.pop") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "pop") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if !(args.len() == 2 || args.len() == 3) {
		return raise_map_type_error(format!(
			"dict.pop() expected 1 or 2 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	let default = args.get(2).copied().unwrap_or(ptr::null_mut());
	unsafe { pon_dict_pop(receiver, args[1], default) }
}

pub(crate) unsafe extern "C" fn dict_update_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.update") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "update") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	// `dict.update(other, **kwargs)`: keyword entries ride a trailing marker
	// appended by the keyword binder and merge AFTER the positional source
	// (later duplicates win, matching CPython's update order).
	let (args, kw_pairs) = match args.split_last() {
		Some((&last, rest)) => match unsafe { crate::types::lazy_iter::kw_marker_pairs(last) } {
			Some(pairs) => (rest, pairs),
			None => (args, &[][..]),
		},
		None => (args, &[][..]),
	};
	if args.len() > 2 {
		return raise_map_type_error(format!(
			"update expected at most 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	if let Some(&other) = args.get(1) {
		if unsafe { pon_dict_update(receiver, other) }.is_null() {
			return ptr::null_mut();
		}
	}
	for &(name, value) in kw_pairs {
		let Some(text) = crate::intern::resolve(name) else {
			return raise_map_type_error("dict.update() keyword name is not interned".to_owned());
		};
		let key = unsafe { crate::abi::pon_const_str(text.as_ptr(), text.len()) };
		if key.is_null() {
			return ptr::null_mut();
		}
		if unsafe { pon_dict_set_item_status(receiver, key, value) } < 0 {
			return ptr::null_mut();
		}
	}
	crate::dynexec::sync_globals_dict_bulk(receiver);
	map_none()
}
pub(crate) unsafe extern "C" fn dict_popitem_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.popitem") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "popitem") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"dict.popitem() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	unsafe { pon_dict_popitem(receiver) }
}

pub(crate) unsafe extern "C" fn dict_clear_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict.clear") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	let receiver = match ensure_dict_method_receiver(args, "clear") {
		Ok(receiver) => receiver,
		Err(raised) => return raised,
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"dict.clear() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	if unsafe { pon_dict_clear(receiver) }.is_null() {
		return ptr::null_mut();
	}
	map_none()
}

/// Returns a bound dict method object for attribute lookup.
pub unsafe fn pon_dict_bound_method(map: *mut PyObject, name: &str) -> *mut PyObject {
	match name {
		"get" => alloc_bound_native_method(map, name, dict_get_method_trampoline),
		"keys" => alloc_bound_native_method(map, name, dict_keys_method_trampoline),
		"values" => alloc_bound_native_method(map, name, dict_values_method_trampoline),
		"items" => alloc_bound_native_method(map, name, dict_items_method_trampoline),
		"setdefault" => alloc_bound_native_method(map, name, dict_setdefault_method_trampoline),
		"pop" => alloc_bound_native_method(map, name, dict_pop_method_trampoline),
		"update" => alloc_bound_native_method(map, name, dict_update_method_trampoline),
		"copy" => alloc_bound_native_method(map, name, dict_copy_method_trampoline),
		"popitem" => alloc_bound_native_method(map, name, dict_popitem_method_trampoline),
		"clear" => alloc_bound_native_method(map, name, dict_clear_method_trampoline),
		_ => crate::descr::native_instance_surface_attr(map, name),
	}
}

/// Returns a bound `dict.get` method object for attribute lookup.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_get_bound_method(map: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map);
	unsafe { pon_dict_bound_method(map, "get") }
}

/// `dict.setdefault(key, default=None)` helper.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_setdefault(
	map: *mut PyObject,
	key: *mut PyObject,
	default: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(map, key, default);
	super::catch_object_helper(|| {
		let value = match super::with_runtime(|runtime| {
			if default.is_null() {
				none_object(runtime)
			} else {
				default
			}
		}) {
			Some(value) => value,
			None => return null_error("runtime is not initialized"),
		};
		let _guard = crate::sync::begin_critical_section(map);
		match unsafe { dict::dict_setdefault(map, key, value) } {
			Ok((value, inserted)) => {
				if inserted {
					crate::dynexec::sync_globals_dict_set(map, key, value);
				}
				value
			},
			Err(message) => null_error(message),
		}
	})
}

/// `dict.pop(key[, default])` helper. A NULL `default` means no default was
/// supplied.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_pop(
	map: *mut PyObject,
	key: *mut PyObject,
	default: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(map, key, default);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section(map);
		match unsafe { dict::dict_remove(map, key) } {
			Ok(Some(value)) => {
				crate::dynexec::sync_globals_dict_delete(map, key);
				value
			},
			Ok(None) if !default.is_null() => default,
			Ok(None) => raise_key_error(key),
			Err(message) => null_error(message),
		}
	})
}
/// `dict.popitem()` helper: LIFO removal returning a `(key, value)` pair;
/// an empty dict raises `KeyError('popitem(): dictionary is empty')`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_popitem(map: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section(map);
		match unsafe { dict::dict_pop_last(map) } {
			Ok(Some((key, value))) => {
				crate::dynexec::sync_globals_dict_delete(map, key);
				match super::with_runtime(|runtime| {
					super::seq::alloc_tuple_from_slice(runtime, &[key, value])
				}) {
					Some(Ok(pair)) => pair,
					Some(Err(message)) => null_error(message),
					None => null_error("runtime is not initialized"),
				}
			},
			Ok(None) => {
				let message = "popitem(): dictionary is empty";
				let text = unsafe { super::pon_const_str(message.as_ptr(), message.len()) };
				if text.is_null() {
					return null_error("failed to allocate popitem KeyError message");
				}
				unsafe { super::exc::pon_raise_key_error(text) }
			},
			Err(message) => null_error(message),
		}
	})
}

/// `dict.clear()` helper: removes every entry; NULL only on a raised error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_clear(map: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section(map);
		match unsafe { dict::dict_clear(map) } {
			Ok(keys) => {
				for key in keys {
					crate::dynexec::sync_globals_dict_delete(map, key);
				}
				map_none()
			},
			Err(message) => null_error(message),
		}
	})
}
/// Returns a live `dict_keys` view for a dict.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_keys(map: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map);
	dict_view_for_map(map, dict::DictIterKind::Keys)
}

/// Returns a live `dict_values` view for a dict.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_values(map: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map);
	dict_view_for_map(map, dict::DictIterKind::Values)
}

/// Returns a live `dict_items` view for a dict.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_items(map: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map);
	dict_view_for_map(map, dict::DictIterKind::Items)
}

/// Returns an insertion-order key iterator for a dict.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_iter_keys(map: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(map);
	super::catch_object_helper(|| {
		if unsafe { !dict::has_dict_storage(map) } {
			return null_error("expected dict object");
		}
		match super::with_runtime(|runtime| {
			register_map_types(runtime);
			alloc_dict_iter(runtime, map, dict::DictIterKind::Keys)
		}) {
			Some(iter) => iter,
			None => null_error("runtime is not initialized"),
		}
	})
}

/// Advances a dictionary iterator.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_dict_iter_next(iterator: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(iterator);
	super::catch_object_helper(|| {
		if unsafe { !dict::is_dict_iter(iterator) } {
			return null_error("expected dict iterator object");
		}
		let dict = unsafe { (*iterator.cast::<dict::PyDictIter>()).dict };
		let _guard = crate::sync::begin_critical_section2(iterator, dict);
		let iter = unsafe { &mut *iterator.cast::<dict::PyDictIter>() };
		let entries = match unsafe { dict::dict_ref(iter.dict) } {
			Ok(storage) => &storage.entries,
			Err(message) => return null_error(message),
		};
		let Some(entry) = entries.get(iter.index).copied() else {
			return raise_stop_iteration();
		};
		iter.index += 1;
		match iter.kind {
			dict::DictIterKind::Keys => entry.key,
			dict::DictIterKind::Values => entry.value,
			dict::DictIterKind::Items => {
				match super::with_runtime(|runtime| {
					super::seq::alloc_tuple_from_slice(runtime, &[entry.key, entry.value])
				}) {
					Some(Ok(pair)) => pair,
					Some(Err(message)) => return null_error(message),
					None => return null_error("runtime is not initialized"),
				}
			},
		}
	})
}

fn dict_view_for_map(map: *mut PyObject, kind: dict::DictIterKind) -> *mut PyObject {
	super::catch_object_helper(|| {
		if unsafe { !dict::has_dict_storage(map) } {
			return null_error("expected dict object");
		}
		match super::with_runtime(|runtime| {
			register_map_types(runtime);
			alloc_dict_view(runtime, map, kind)
		}) {
			Some(view) => view,
			None => null_error("runtime is not initialized"),
		}
	})
}

fn dict_view_type_name(kind: dict::DictIterKind) -> &'static str {
	match kind {
		dict::DictIterKind::Keys => "dict_keys",
		dict::DictIterKind::Values => "dict_values",
		dict::DictIterKind::Items => "dict_items",
	}
}

fn dict_projection_entries(
	map: *mut PyObject,
	kind: dict::DictIterKind,
) -> Result<Rooted<*mut PyObject>, String> {
	let entries = unsafe { dict::dict_entries_snapshot(map)? };
	Ok(match kind {
		dict::DictIterKind::Keys => entries.into_iter().map(|entry| entry.key).collect(),
		dict::DictIterKind::Values => entries.into_iter().map(|entry| entry.value).collect(),
		dict::DictIterKind::Items => {
			let mut projected = Rooted::new();
			for entry in entries {
				let pair = match super::with_runtime(|runtime| {
					super::seq::alloc_tuple_from_slice(runtime, &[entry.key, entry.value])
				}) {
					Some(Ok(pair)) => pair,
					Some(Err(message)) => return Err(message),
					None => return Err("runtime is not initialized".to_owned()),
				};
				projected.push(pair);
			}
			projected
		},
	})
}

fn dict_view_set_entries(view: *mut PyObject) -> Result<Rooted<*mut PyObject>, String> {
	let Some(view_ref) = (unsafe { dict::dict_view_ref(view) }) else {
		return Err("expected dict view object".to_owned());
	};
	if view_ref.kind == dict::DictIterKind::Values {
		return Err("dict_values object is not set-like".to_owned());
	}
	dict_projection_entries(view_ref.dict, view_ref.kind)
}

fn set_binary_rhs_entries(object: *mut PyObject) -> Result<Rooted<*mut PyObject>, String> {
	if unsafe { dict::is_setlike_dict_view(object) } {
		dict_view_set_entries(object)
	} else {
		unsafe { set_::entries_snapshot(object) }
	}
}

fn push_repr_text(out: &mut String, object: *mut PyObject) -> Result<(), ()> {
	out.push_str(&crate::native::builtins_mod::try_repr_text(object)?);
	Ok(())
}

/// Returns a fresh iterator over a dictionary view's current contents.
pub unsafe extern "C" fn pon_dict_view_iter(view: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(view);
	super::catch_object_helper(|| {
		let Some(view_ref) = (unsafe { dict::dict_view_ref(view) }) else {
			return null_error("expected dict view object");
		};
		match super::with_runtime(|runtime| {
			register_map_types(runtime);
			alloc_dict_iter(runtime, view_ref.dict, view_ref.kind)
		}) {
			Some(iter) => iter,
			None => null_error("runtime is not initialized"),
		}
	})
}

/// Returns CPython-style
/// `dict_keys([...])`/`dict_values([...])`/`dict_items([...])` repr text.
pub unsafe extern "C" fn pon_dict_view_repr(view: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(view);
	super::catch_object_helper(|| {
		let Some(view_ref) = (unsafe { dict::dict_view_ref(view) }) else {
			return null_error("expected dict view object");
		};
		let entries = match unsafe { dict::dict_entries_snapshot(view_ref.dict) } {
			Ok(entries) => entries,
			Err(message) => return null_error(message),
		};
		// CPython marks the view itself, so a cycle needs a stored view.
		let Some(_guard) = crate::native::builtins_mod::ReprGuard::enter(view) else {
			return unsafe { super::pon_const_str("...".as_ptr(), 3) };
		};
		let mut out = String::new();
		out.push_str(dict_view_type_name(view_ref.kind));
		out.push_str("([");
		for (index, entry) in entries.iter().enumerate() {
			if index > 0 {
				out.push_str(", ");
			}
			let repr_result = match view_ref.kind {
				dict::DictIterKind::Keys => push_repr_text(&mut out, entry.key),
				dict::DictIterKind::Values => push_repr_text(&mut out, entry.value),
				dict::DictIterKind::Items => {
					out.push('(');
					if push_repr_text(&mut out, entry.key).is_err() {
						Err(())
					} else {
						out.push_str(", ");
						if push_repr_text(&mut out, entry.value).is_err() {
							Err(())
						} else {
							out.push(')');
							Ok(())
						}
					}
				},
			};
			if repr_result.is_err() {
				return ptr::null_mut();
			}
		}
		out.push_str("])");
		let text = unsafe { super::pon_const_str(out.as_ptr(), out.len()) };
		if text.is_null() {
			null_error("failed to allocate dict view repr")
		} else {
			text
		}
	})
}

fn dict_view_contains(view: *mut PyObject, item: *mut PyObject) -> Result<bool, String> {
	let Some(view_ref) = (unsafe { dict::dict_view_ref(view) }) else {
		return Err("expected dict view object".to_owned());
	};
	match view_ref.kind {
		dict::DictIterKind::Keys => {
			Ok(unsafe { dict::dict_get_locked(view_ref.dict, item)? }.is_some())
		},
		dict::DictIterKind::Values => {
			let entries = unsafe { dict::dict_entries_snapshot(view_ref.dict)? };
			for entry in entries {
				if unsafe { dict::object_equal(entry.value, item)? } {
					return Ok(true);
				}
			}
			Ok(false)
		},
		dict::DictIterKind::Items => {
			let Some(pair) = (unsafe { super::seq::tuple_storage_slice(item) }) else {
				return Ok(false);
			};
			if pair.len() != 2 {
				return Ok(false);
			}
			let Some(value) = (unsafe { dict::dict_get_locked(view_ref.dict, pair[0])? }) else {
				return Ok(false);
			};
			// The comparison may remove it from the dict.
			let value = Rooted::from(vec![value]);
			unsafe { dict::object_equal(value[0], pair[1]) }
		},
	}
}

/// Contains predicate for dictionary views. Returns `1`, `0`, or `-1` on error.
pub unsafe extern "C" fn pon_dict_view_contains_status(
	view: *mut PyObject,
	item: *mut PyObject,
) -> c_int {
	crate::untag_prelude!(err = -1; view, item);
	super::catch_status_helper(|| contains_result(dict_view_contains(view, item)))
}

#[derive(Clone, Copy)]
enum DictViewSetOp {
	Difference,
	Intersection,
	Union,
	SymmetricDifference,
}

/// What a set operation looks elements up in.
enum Operand {
	/// A set or frozenset, which is searched in place.
	Set(*mut PyObject),
	Elements(Elements),
}

impl Operand {
	fn len(&self) -> Result<usize, String> {
		match self {
			Self::Set(set) => unsafe { set_::set_len(*set) },
			Self::Elements(elements) => Ok(elements.len()),
		}
	}

	fn contains(&mut self, item: *mut PyObject, hash: isize) -> Result<bool, String> {
		match self {
			Self::Set(set) => unsafe { set_::set_contains_hashed(*set, item, hash) },
			Self::Elements(elements) => unsafe { elements.contains(item, hash) },
		}
	}

	fn into_elements(self) -> Result<Elements, String> {
		match self {
			Self::Set(set) => unsafe { Elements::of_set(set) },
			Self::Elements(elements) => Ok(elements),
		}
	}
}

/// The set or frozenset that a method argument is, if any.
fn set_argument(object: *mut PyObject) -> Option<*mut PyObject> {
	let set = crate::tag::untag_arg(object);
	unsafe { set_::is_any_set(set) }.then_some(set)
}

fn is_exact_dict(object: *mut PyObject) -> bool {
	unsafe { dict::is_dict(object) && !set_::is_class_instance(object) }
}

/// The elements of a set, frozenset or exact dict, whose hashes are known. They
/// are not compared: two keys may have become equal since they were added.
fn hashed_elements(object: *mut PyObject) -> Option<Result<Elements, String>> {
	if let Some(set) = set_argument(object) {
		return Some(unsafe { Elements::of_set(set) });
	}
	is_exact_dict(object).then(|| unsafe { Elements::of_dict(object) })
}

/// Hashes the elements of a set-method argument that is no set, and passes them
/// to `add`. With `whole`, the entries of a dict view all come from one moment.
fn hash_argument(
	object: *mut PyObject,
	whole: bool,
	add: &mut dyn FnMut(*mut PyObject, isize) -> Result<(), String>,
) -> Result<(), String> {
	let mut visit = |item| {
		add(item, unsafe { set_::hash_set_element(item)? })?;
		Ok(false)
	};
	if whole && unsafe { dict::is_setlike_dict_view(object) } {
		for &item in &dict_view_set_entries(object)? {
			visit(item)?;
		}
		return Ok(());
	}
	visit_set_argument(object, &mut visit)
}

/// The distinct elements of a method argument.
fn distinct_argument(object: *mut PyObject, whole: bool) -> Result<Elements, String> {
	if let Some(set) = set_argument(object) {
		return unsafe { Elements::of_set(set) };
	}
	if let Some(keys) = hashed_elements(object) {
		return unsafe { keys?.into_distinct() };
	}
	let mut elements = Elements::default();
	hash_argument(object, whole, &mut |item, hash| unsafe { elements.insert(item, hash) })?;
	Ok(elements)
}

/// The result of any operation but an intersection. `view` tells whether an
/// operand of an operator is a dict view.
///
/// Which operand is looked up in which decides whose `__eq__` runs. It is the
/// same one as in CPython, where a dict view is first copied to a set that is
/// then updated.
fn combine(
	mut left: Elements,
	right: *mut PyObject,
	op: DictViewSetOp,
	view: bool,
) -> Result<Elements, String> {
	match op {
		DictViewSetOp::Union => {
			if let Some(right) = hashed_elements(right) {
				for (item, hash) in right?.iter() {
					unsafe { left.insert(item, hash)? };
				}
			} else {
				hash_argument(right, view, &mut |item, hash| unsafe { left.insert(item, hash) })?;
			}
			Ok(left)
		},
		DictViewSetOp::Difference => {
			if let Some(set) = set_argument(right) {
				return subtract_set(left, set, view);
			}
			if !view && is_exact_dict(right) {
				let mut keys = unsafe { Elements::of_dict(right)? };
				if left.len() / 4 <= keys.len() {
					return left.filter(|item, hash| Ok(!unsafe { keys.contains(item, hash)? }));
				}
			}
			if view && unsafe { dict::is_setlike_dict_view(right) } {
				let items = unsafe { Elements::hashed(dict_view_set_entries(right)?)? };
				return unsafe { left.without(&items) };
			}
			let mut items = Elements::default();
			hash_argument(right, view, &mut |item, hash| {
				items.push(item, hash);
				Ok(())
			})?;
			unsafe { left.without(&items) }
		},
		DictViewSetOp::SymmetricDifference => {
			let right = distinct_argument(right, view)?;
			let (rest, missing) = if view {
				unsafe { left.split(&right)? }
			} else {
				let (missing, rest) = unsafe { right.split(&left)? };
				(rest, missing)
			};
			Ok(rest.append(&missing))
		},
		DictViewSetOp::Intersection => Err("an intersection has its own function".to_owned()),
	}
}

/// `left` without the elements of a set. In an update of `left`, as opposed to
/// a new set, a much larger set is needed to be searched itself.
fn subtract_set(left: Elements, set: *mut PyObject, update: bool) -> Result<Elements, String> {
	let _guard = crate::sync::begin_critical_section(set);
	let len = unsafe { set_::set_len(set)? };
	let search_set = if update {
		len / 8 > left.len()
	} else {
		left.len() / 4 <= len
	};
	if search_set {
		left.filter(|item, hash| Ok(!unsafe { set_::set_contains_hashed(set, item, hash)? }))
	} else {
		unsafe { left.without(&Elements::of_set(set)?) }
	}
}

/// The elements that are in both `left` and the method argument `other`. As in
/// CPython, they come from the shorter one of two sets, and from `other` if it
/// is as short or no set. An iterable is only read until all are found.
fn intersect(mut left: Operand, other: *mut PyObject) -> Result<Elements, String> {
	if let Some(set) = set_argument(other) {
		let _guard = match left {
			Operand::Set(left) => crate::sync::begin_critical_section2(left, set),
			Operand::Elements(_) => crate::sync::begin_critical_section(set),
		};
		let right = Operand::Set(set);
		let (items, mut container) = if right.len()? > left.len()? {
			(left, right)
		} else {
			(right, left)
		};
		return items
			.into_elements()?
			.filter(|item, hash| container.contains(item, hash));
	}
	let set = match left {
		Operand::Set(set) => set,
		Operand::Elements(_) => ptr::null_mut(),
	};
	let mut found = Elements::default();
	visit_locked(set, other, &mut |item| {
		let hash = unsafe { dict::hash_object(item)? };
		if !left.contains(item, hash)? {
			return Ok(false);
		}
		unsafe { found.insert(item, hash)? };
		Ok(found.len() == left.len()?)
	})?;
	Ok(found)
}

fn dict_view_set_op(
	view: *mut PyObject,
	other: *mut PyObject,
	op: DictViewSetOp,
	reflected: bool,
) -> *mut PyObject {
	super::catch_object_helper(|| {
		if unsafe { !dict::is_setlike_dict_view(view) } {
			return unsafe { super::pon_not_implemented() };
		}
		let is_items = |object| unsafe { dict::type_name(object) } == Some("dict_items");
		let direct = match op {
			DictViewSetOp::Intersection => Some(dict_view_intersection(view, other)),
			DictViewSetOp::SymmetricDifference if is_items(view) && is_items(other) => {
				Some(dict_items_difference(view, other))
			},
			_ => None,
		};
		let elements = direct.unwrap_or_else(|| {
			let (left, right) = if reflected {
				(other, view)
			} else {
				(view, other)
			};
			// The keys of a view on the left are not hashed again.
			let left = match unsafe { dict::dict_view_ref(left) } {
				Some(view) if view.kind == dict::DictIterKind::Keys && is_exact_dict(view.dict) => {
					view.dict
				},
				_ => left,
			};
			combine(distinct_argument(left, true)?, right, op, true)
		});
		match elements {
			Ok(elements) => build_set(false, elements),
			Err(message) => null_error(message),
		}
	})
}

pub unsafe extern "C" fn pon_dict_view_difference(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::Difference, false)
}

pub unsafe extern "C" fn pon_dict_view_intersection(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::Intersection, false)
}

pub unsafe extern "C" fn pon_dict_view_union(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::Union, false)
}

pub unsafe extern "C" fn pon_dict_view_symmetric_difference(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::SymmetricDifference, false)
}

pub unsafe extern "C" fn pon_dict_view_reflected_difference(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::Difference, true)
}

pub unsafe extern "C" fn pon_dict_view_reflected_intersection(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::Intersection, true)
}

pub unsafe extern "C" fn pon_dict_view_reflected_union(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::Union, true)
}

pub unsafe extern "C" fn pon_dict_view_reflected_symmetric_difference(
	view: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(view, other);
	dict_view_set_op(view, other, DictViewSetOp::SymmetricDifference, true)
}

fn dict_view_compare_rhs_entries(
	object: *mut PyObject,
) -> Option<Result<Rooted<*mut PyObject>, String>> {
	if unsafe { dict::is_setlike_dict_view(object) } {
		Some(dict_view_set_entries(object))
	} else if unsafe { set_::is_any_set(object) } {
		Some(unsafe { set_::entries_snapshot(object) })
	} else {
		None
	}
}

/// The object that changes when a set or a dict view does.
fn view_or_set_storage(object: *mut PyObject) -> *mut PyObject {
	unsafe { dict::dict_view_dict(object) }.unwrap_or(object)
}

/// Keeps two dict views or sets as they are while no Python code runs.
fn lock_views(left: *mut PyObject, right: *mut PyObject) -> crate::sync::CriticalSectionGuard {
	crate::sync::begin_critical_section2(view_or_set_storage(left), view_or_set_storage(right))
}

fn view_or_set_contains(container: *mut PyObject, item: *mut PyObject) -> Result<bool, String> {
	if unsafe { dict::is_setlike_dict_view(container) } {
		return dict_view_contains(container, item);
	}
	let _guard = crate::sync::begin_critical_section(container);
	unsafe { set_::set_contains(container, item) }
}

/// Whether a set or a set-like view of a dict contains all `items`.
fn all_in_view_or_set(items: &[*mut PyObject], container: *mut PyObject) -> Result<bool, String> {
	for &item in items {
		if !view_or_set_contains(container, item)? {
			return Ok(false);
		}
	}
	Ok(true)
}

/// Rich comparison for `dict_keys`/`dict_items` views against set-like
/// operands.
pub unsafe extern "C" fn pon_dict_view_richcompare(
	left: *mut PyObject,
	right: *mut PyObject,
	op: c_int,
) -> *mut PyObject {
	crate::untag_prelude!(left, right);
	super::catch_object_helper(|| {
		use crate::abstract_op::{RICH_EQ, RICH_GE, RICH_GT, RICH_LE, RICH_LT, RICH_NE};

		if unsafe { !dict::is_setlike_dict_view(left) } {
			return unsafe { super::pon_not_implemented() };
		}
		let op = match u8::try_from(op) {
			Ok(op) => op,
			Err(_) => return null_error("unknown rich comparison operation"),
		};
		if !matches!(op, RICH_EQ | RICH_NE | RICH_LE | RICH_GE | RICH_LT | RICH_GT) {
			return unsafe { super::pon_not_implemented() };
		}
		let _guard = lock_views(left, right);
		let right_entries = match dict_view_compare_rhs_entries(right) {
			Some(Ok(entries)) => entries,
			Some(Err(message)) => return null_error(message),
			None => return unsafe { super::pon_not_implemented() },
		};
		let left_entries = match dict_view_set_entries(left) {
			Ok(entries) => entries,
			Err(message) => return null_error(message),
		};
		let (left_len, right_len) = (left_entries.len(), right_entries.len());
		let contained = match op {
			RICH_EQ | RICH_NE => {
				(left_len == right_len).then(|| all_in_view_or_set(&left_entries, right))
			},
			RICH_LE => (left_len <= right_len).then(|| all_in_view_or_set(&left_entries, right)),
			RICH_LT => (left_len < right_len).then(|| all_in_view_or_set(&left_entries, right)),
			RICH_GE => (left_len >= right_len).then(|| all_in_view_or_set(&right_entries, left)),
			_ => (left_len > right_len).then(|| all_in_view_or_set(&right_entries, left)),
		};
		let contained = match contained.unwrap_or(Ok(false)) {
			Ok(contained) => contained,
			Err(message) => return null_error(message),
		};
		let result = contained != (op == RICH_NE);
		unsafe { super::number::pon_const_bool(c_int::from(result)) }
	})
}

fn dict_view_is_disjoint(view: *mut PyObject, other: *mut PyObject) -> Result<bool, String> {
	// As in CPython, the shorter one is searched for in the other.
	if is_exact_set_or_view(other) {
		let _guard = lock_views(view, other);
		let entries = dict_view_set_entries(view)?;
		if set_binary_rhs_entries(other)?.len() > entries.len() {
			for &item in entries.iter() {
				if view_or_set_contains(other, item)? {
					return Ok(false);
				}
			}
			return Ok(true);
		}
	}
	if is_ordered_keys(other) {
		let entries = dict_view_set_entries(view)?;
		let other_entries = set_argument_entries(other)?;
		if other_entries.len() > entries.len() {
			let mut other_entries = unsafe { Elements::distinct(&other_entries)? };
			for &item in entries.iter() {
				let hash = unsafe { set_::hash_set_element(item)? };
				if unsafe { other_entries.contains(item, hash)? } {
					return Ok(false);
				}
			}
			return Ok(true);
		}
	}
	let mut disjoint = true;
	visit_set_argument(other, &mut |item| {
		disjoint = !dict_view_contains(view, item)?;
		Ok(!disjoint)
	})?;
	Ok(disjoint)
}

/// Whether this is the view that `OrderedDict.keys()` returns.
fn is_ordered_keys(object: *mut PyObject) -> bool {
	let name = unsafe { dict::type_name(object) };
	name == Some("_OrderedDictKeysView")
}

fn is_exact_set_or_view(object: *mut PyObject) -> bool {
	matches!(
		unsafe { dict::type_name(object) },
		Some("set" | "frozenset" | "dict_keys" | "dict_items")
	)
}

/// The entries of `view & other` in either order. The values of a dict may have
/// no hash, so only the pairs that both have are hashed.
fn dict_view_intersection(view: *mut PyObject, other: *mut PyObject) -> Result<Elements, String> {
	let is_view = unsafe { dict::is_setlike_dict_view(other) };
	if !is_view && !is_ordered_keys(other) && set_argument(other).is_none() {
		let mut found = Elements::default();
		visit_set_argument(other, &mut |item| {
			if dict_view_contains(view, item)? {
				unsafe { found.insert_item(item)? };
			}
			Ok(false)
		})?;
		return Ok(found);
	}
	let _guard = lock_views(view, other);
	let view_entries = dict_view_set_entries(view)?;
	let other_entries = set_argument_entries(other)?;
	let is_set = unsafe { dict::type_name(other) } == Some("set");
	if is_ordered_keys(other) && other_entries.len() > view_entries.len() {
		// CPython searches for each entry of `view`, which must have a hash.
		for &item in view_entries.iter() {
			unsafe { set_::hash_set_element(item)? };
		}
	}
	// As in CPython, the shorter one is searched for in the other.
	let (items, container) = if is_set && other_entries.len() >= view_entries.len()
		|| is_view && other_entries.len() > view_entries.len()
	{
		(view_entries, other)
	} else {
		(other_entries, view)
	};
	let mut found = Rooted::new();
	for &item in items.iter() {
		if view_or_set_contains(container, item)? {
			found.push(item);
		}
	}
	unsafe { Elements::distinct(&found) }
}

/// The entries of `left ^ right` for two views of items.
fn dict_items_difference(left: *mut PyObject, right: *mut PyObject) -> Result<Elements, String> {
	// A comparison may change the dicts, so both are copied first.
	let mut copies = Rooted::new();
	for view in [left, right] {
		let Some(view_ref) = (unsafe { dict::dict_view_ref(view) }) else {
			return Err("expected dict view object".to_owned());
		};
		let mut args = [view_ref.dict];
		let copy = unsafe { dict_copy_method_trampoline(args.as_mut_ptr(), 1) };
		if copy.is_null() {
			return Err("dict copy failed".to_owned());
		}
		copies.push(copy);
		let view = dict_view_for_map(copy, dict::DictIterKind::Items);
		if view.is_null() {
			return Err("dict view failed".to_owned());
		}
		copies.push(view);
	}
	let (left, right) = (copies[1], copies[3]);
	let mut found = Rooted::new();
	for (view, other) in [(left, right), (right, left)] {
		for &item in dict_view_set_entries(view)?.iter() {
			if !dict_view_contains(other, item)? {
				found.push(item);
			}
		}
	}
	unsafe { Elements::distinct(&found) }
}

unsafe extern "C" fn dict_view_isdisjoint_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "dict view.isdisjoint") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"isdisjoint() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	if unsafe { !dict::is_setlike_dict_view(args[0]) } {
		return raise_map_type_error("isdisjoint() requires a set-like dict view");
	}
	match dict_view_is_disjoint(args[0], args[1]) {
		Ok(value) => unsafe { super::number::pon_const_bool(c_int::from(value)) },
		Err(message) => null_error(message),
	}
}

/// Returns a bound dictionary-view method object for attribute lookup.
pub unsafe fn pon_dict_view_bound_method(view: *mut PyObject, name: &str) -> *mut PyObject {
	match name {
		"isdisjoint" => alloc_bound_native_method(view, name, dict_view_isdisjoint_method_trampoline),
		_ => crate::descr::native_instance_surface_attr(view, name),
	}
}

/// Adds an element to a set and returns the receiver.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_add(set: *mut PyObject, item: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(set, item);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section(set);
		match unsafe { set_::set_add(set, item) } {
			Ok(()) => set,
			Err(message) => null_error(message),
		}
	})
}

/// Adds every element of `iterable` to `set` and returns the receiver.
///
/// Backs `InstKind::SetUpdate` for starred set displays (`{*a, b}`): items
/// are added one at a time AS the iterable is advanced, so hash/eq side
/// effects interleave with iteration exactly like CPython's `SET_UPDATE`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_update(
	set: *mut PyObject,
	iterable: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(set, iterable);
	let iterable = crate::native::collections::stable_iterable(iterable);
	let iter = unsafe { super::iter::pon_get_iter(iterable, ptr::null_mut()) };
	if iter.is_null() {
		// Mirror `sequence_to_vec`: iterables without `tp_iter` (indexed
		// sequences such as str) fall back to materialized indexing.
		if !super::exc::clear_type_error() {
			return ptr::null_mut();
		}
		let values = match super::seq::sequence_to_vec(iterable) {
			Ok(values) => values,
			Err(message) => return null_error(message),
		};
		for &item in &values {
			if unsafe { pon_set_add(set, item) }.is_null() {
				return ptr::null_mut();
			}
		}
		return set;
	}
	loop {
		let item = unsafe { super::iter::pon_iter_next(iter, ptr::null_mut()) };
		if item.is_null() {
			return if super::exc::iteration_finished() {
				set
			} else {
				ptr::null_mut()
			};
		}
		// Delegates per-element semantics (untag, critical section, error
		// path) to the existing SetAdd helper.
		if unsafe { pon_set_add(set, item) }.is_null() {
			return ptr::null_mut();
		}
	}
}

/// Discards an element from a set and returns None.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_discard(set: *mut PyObject, item: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(set, item);
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section(set);
		match unsafe { set_::set_discard(set, item) } {
			Ok(()) => map_none(),
			Err(message) => null_error(message),
		}
	})
}

/// Contains predicate for sequence/dict/set/frozenset. Returns `1`, `0`, or
/// `-1` on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_contains(container: *mut PyObject, item: *mut PyObject) -> c_int {
	crate::untag_prelude!(err = -1; container, item);
	super::catch_status_helper(|| {
		if unsafe { dict::is_dict(container) } {
			let _guard = crate::sync::begin_critical_section(container);
			return contains_result(unsafe { dict::dict_contains(container, item) });
		}
		if unsafe { set_::is_any_set(container) } {
			let _guard = crate::sync::begin_critical_section(container);
			return contains_result(unsafe { set_::set_contains(container, item) });
		}
		if let Some(slot) = unsafe { sequence_contains_slot(container) } {
			let status = unsafe { slot(container, item) };
			return if status < 0 {
				-1
			} else if status == 0 {
				0
			} else {
				1
			};
		}
		// Python-level `__contains__` (heap instances, e.g. WeakSet).
		let container_type = unsafe { (*container).ob_type.cast_mut() };
		let hook = unsafe {
			crate::descr::lookup_in_type(container_type, crate::intern::intern("__contains__"))
		};
		if hook.is_null() {
			// CPython `PySequence_Contains` -> `_PySequence_IterSearch`:
			// without `__contains__`, membership is equality over iteration
			// (including the legacy `__getitem__` sequence protocol).
			let iter = unsafe { super::iter::pon_get_iter(container, ptr::null_mut()) };
			if iter.is_null() {
				if !super::exc::clear_type_error() {
					return -1;
				}
				let message = format!("argument of type '{}' is not a container or iterable", unsafe {
					(*container_type).name()
				});
				unsafe { super::exc::pon_raise_type_error(message.as_ptr(), message.len()) };
				return -1;
			}
			loop {
				let candidate = unsafe { super::iter::pon_iter_next(iter, ptr::null_mut()) };
				if candidate.is_null() {
					if super::exc::pending_exception_is("StopIteration") {
						crate::thread_state::pon_err_clear();
						return 0;
					}
					return -1;
				}
				// Identity shortcut mirrors CPython `PyObject_RichCompareBool`.
				if candidate == item {
					return 1;
				}
				let verdict = unsafe {
					crate::abstract_op::rich_compare(crate::abstract_op::RICH_EQ, item, candidate)
				};
				if verdict.is_null() {
					return -1;
				}
				match unsafe { super::pon_is_true(verdict) } {
					0 => {},
					1 => return 1,
					_ => return -1,
				}
			}
		}
		// CPython `slot_sq_contains`: `__contains__ = None` BLOCKS the
		// protocol (no iteration fallback) — `0 in obj` raises TypeError,
		// exactly the no-container message. Guarded before `descriptor_get`
		// so the None never reaches a call site ("callee is not callable").
		let hook_value = crate::tag::untag_arg(hook);
		let hook_is_none = !hook_value.is_null() && {
			let hook_type = unsafe { (*hook_value).ob_type };
			!hook_type.is_null() && unsafe { (*hook_type).name() == "NoneType" }
		};
		if hook_is_none {
			let message = format!("argument of type '{}' is not a container or iterable", unsafe {
				(*container_type).name()
			});
			unsafe { super::exc::pon_raise_type_error(message.as_ptr(), message.len()) };
			return -1;
		}
		let bound = unsafe { crate::descr::descriptor_get(hook, container, container_type) };
		if bound.is_null() {
			return -1;
		}
		let result = unsafe { crate::descr::call_with_one(bound, item) };
		if result.is_null() {
			return -1;
		}
		unsafe { super::pon_is_true(result) }
	})
}

fn contains_result(result: Result<bool, String>) -> c_int {
	match result {
		Ok(true) => 1,
		Ok(false) => 0,
		Err(message) => status_error(message),
	}
}

unsafe fn sequence_contains_slot(
	object: *mut PyObject,
) -> Option<unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> c_int> {
	if object.is_null() {
		return None;
	}
	let ty = unsafe { (*object).ob_type.cast_mut() };
	if ty.is_null() {
		return None;
	}
	unsafe {
		(*ty.cast::<PyType>())
			.tp_as_sequence
			.as_ref()
			.and_then(|methods| methods.sq_contains)
	}
}

/// Returns an iterator over a set/frozenset.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_iter(set: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(set);
	super::catch_object_helper(|| {
		if unsafe { !set_::is_any_set(set) } {
			return null_error("expected set or frozenset object");
		}
		// Not under the runtime lock, which set methods take while they hold this
		// one.
		let len = {
			let _guard = crate::sync::begin_critical_section(set);
			unsafe { set_contents(set) }.0.len()
		};
		match super::with_runtime(|runtime| alloc_set_iter(runtime, set, len)) {
			Some(iter) => iter,
			None => null_error("runtime is not initialized"),
		}
	})
}

/// Advances a set/frozenset iterator.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_iter_next(iterator: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(iterator);
	super::catch_object_helper(|| {
		if !matches!(unsafe { dict::type_name(iterator) }, Some("set_iterator")) {
			return null_error("expected set iterator object");
		}
		let set = unsafe { (*iterator.cast::<set_::PySetIter>()).set };
		if set.is_null() {
			return raise_stop_iteration();
		}
		let value = {
			let _guard = crate::sync::begin_critical_section2(iterator, set);
			let iter = unsafe { &mut *iterator.cast::<set_::PySetIter>() };
			let (entries, version) = unsafe { set_contents(set) };
			if entries.len() == iter.used {
				Some(iter.advance(entries, version))
			} else {
				iter.used = usize::MAX;
				None
			}
		};
		match value {
			Some(value) if value.is_null() => raise_stop_iteration(),
			Some(value) => value,
			None => super::exc::raise_kind_error_text(
				crate::types::exc::ExceptionKind::RuntimeError,
				"Set changed size during iteration",
			),
		}
	})
}

/// The operator `operate` of a set, which other objects may define with it.
pub(crate) unsafe fn set_operator(
	operate: unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject,
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	let is_set = |object| unsafe {
		set_::is_any_set(crate::tag::untag_arg(object)) || dict::is_setlike_dict_view(object)
	};
	if is_set(left) && is_set(right) {
		unsafe { operate(left, right) }
	} else {
		unsafe { super::pon_not_implemented() }
	}
}

/// An operator such as `set |= other`, which works like the set method `name`.
pub(crate) unsafe fn set_inplace_operator(
	name: &str,
	set: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	if !unsafe { set_::is_any_set(crate::tag::untag_arg(other)) } {
		return unsafe { super::pon_not_implemented() };
	}
	let method = match name {
		"update" => set_update_method_trampoline,
		"intersection_update" => set_intersection_update_method_trampoline,
		"difference_update" => set_difference_update_method_trampoline,
		_ => set_symmetric_difference_update_method_trampoline,
	} as unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject;
	let mut operands = [set, other];
	if unsafe { method(operands.as_mut_ptr(), operands.len()) }.is_null() {
		return ptr::null_mut();
	}
	set
}

fn set_binary_op(left: *mut PyObject, right: *mut PyObject, op: DictViewSetOp) -> *mut PyObject {
	super::catch_object_helper(|| {
		let _guard = crate::sync::begin_critical_section2(left, right);
		let view = unsafe { dict::is_setlike_dict_view(right) };
		let elements = if matches!(op, DictViewSetOp::Intersection) {
			intersect(Operand::Set(left), right)
		} else {
			unsafe { Elements::of_set(left) }.and_then(|elements| combine(elements, right, op, view))
		};
		let frozen = unsafe { frozenset::is_frozenset(left) } && !view;
		match elements {
			Ok(elements) => build_set(frozen, elements),
			Err(message) => null_error(message),
		}
	})
}

/// Returns `left | right` for set/frozenset operands.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_union(left: *mut PyObject, right: *mut PyObject) -> *mut PyObject {
	crate::untag_prelude!(left, right);
	set_binary_op(left, right, DictViewSetOp::Union)
}

/// Returns `left & right` for set/frozenset operands.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_intersection(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(left, right);
	if unsafe { dict::is_setlike_dict_view(right) } {
		return dict_view_set_op(right, left, DictViewSetOp::Intersection, true);
	}
	set_binary_op(left, right, DictViewSetOp::Intersection)
}

/// Returns `left - right` for set/frozenset operands.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_difference(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(left, right);
	set_binary_op(left, right, DictViewSetOp::Difference)
}

/// Returns `left ^ right` for set/frozenset operands.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_set_symmetric_difference(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	crate::untag_prelude!(left, right);
	set_binary_op(left, right, DictViewSetOp::SymmetricDifference)
}

/// Passes the elements of a set-method argument to `visit` until it returns
/// `true`: set flavors from a snapshot, any other iterable as it advances
/// (CPython coerces arbitrary iterables, `str` included, and reads no further
/// than the answer needs).
fn visit_set_argument(
	object: *mut PyObject,
	visit: &mut dyn FnMut(*mut PyObject) -> Result<bool, String>,
) -> Result<(), String> {
	let snapshot = unsafe { set_::entries_snapshot(object) };
	let object = if snapshot.is_ok() {
		object
	} else {
		crate::native::collections::stable_iterable(object)
	};
	let entries = match snapshot {
		Ok(entries) => entries,
		Err(_) => {
			let iter = unsafe { super::iter::pon_get_iter(object, ptr::null_mut()) };
			if !iter.is_null() {
				loop {
					let item = unsafe { super::iter::pon_iter_next(iter, ptr::null_mut()) };
					if item.is_null() {
						return if super::exc::iteration_finished() {
							Ok(())
						} else {
							Err("iteration raised an exception".to_owned())
						};
					}
					if visit(item)? {
						return Ok(());
					}
				}
			}
			// Mirror `pon_set_update`: iterables without `tp_iter` (indexed
			// sequences such as str) fall back to materialized indexing.
			if !super::exc::clear_type_error() {
				return Err("iteration raised an exception".to_owned());
			}
			super::seq::sequence_to_vec(object)?
		},
	};
	for &item in &entries {
		if visit(item)? {
			break;
		}
	}
	Ok(())
}

/// As [`visit_set_argument`], but `set`, if any, stays locked meanwhile if
/// `object` is a list, tuple, dict or dict view without instances of Python
/// classes. No Python code runs then, so `set` is seen in one state.
fn visit_locked(
	set: *mut PyObject,
	object: *mut PyObject,
	visit: &mut dyn FnMut(*mut PyObject) -> Result<bool, String>,
) -> Result<(), String> {
	let is_plain = !set.is_null()
		&& unsafe {
			!set_::is_class_instance(object)
				&& (matches!(dict::type_name(object), Some("list" | "tuple"))
					|| dict::is_dict(object)
					|| dict::is_dict_view(object))
		};
	if is_plain {
		// Reading an iterator would give up the lock, so that is done first.
		let items = set_argument_entries(object)?;
		if !items
			.iter()
			.any(|&item| unsafe { set_::is_class_instance(item) })
		{
			let _guard = crate::sync::begin_critical_section(set);
			for &item in &items {
				if visit(item)? {
					break;
				}
			}
			return Ok(());
		}
	}
	visit_set_argument(object, visit)
}

/// Collects every element of a set-method argument. The accumulated `Vec` is
/// registered as a root, because advancing an iterator can re-enter pon.
fn set_argument_entries(object: *mut PyObject) -> Result<Rooted<*mut PyObject>, String> {
	let mut entries = Rooted::new();
	visit_set_argument(object, &mut |item| {
		entries.push(item);
		Ok(false)
	})?;
	Ok(entries)
}

fn set_is_subset(left: *mut PyObject, right: *mut PyObject) -> *mut PyObject {
	// `right` may be any iterable (CPython `set.issubset` coerces its
	// argument): every receiver element must appear in the argument.
	let other = crate::tag::untag_arg(right);
	let result = unsafe {
		if set_::is_any_set(other) {
			set_::set_is_subset(left, other)
		} else {
			intersect(Operand::Set(left), right)
				.and_then(|both| Ok(both.len() == set_::set_len(left)?))
		}
	};
	match result {
		Ok(value) => unsafe { super::number::pon_const_bool(c_int::from(value)) },
		Err(message) => null_error(message),
	}
}

/// Whether some element of the method argument `other` is (`present`) or is not
/// in `set`.
fn argument_has_member(
	set: *mut PyObject,
	other: *mut PyObject,
	present: bool,
) -> Result<bool, String> {
	let mut decided = false;
	visit_locked(set, other, &mut |item| {
		let hash = unsafe { set_::hash_set_element(item)? };
		decided = unsafe { set_::set_contains_hashed(set, item, hash)? } == present;
		Ok(decided)
	})?;
	Ok(decided)
}

/// Dual of `set_is_subset`: every argument element must appear in the
/// receiver.  `ipaddress._parse_hextet` guards hex digits with
/// `_HEX_DIGITS.issuperset(hextet_str)` during `_IPv6Constants` module exec.
fn set_is_superset(left: *mut PyObject, right: *mut PyObject) -> *mut PyObject {
	let other = crate::tag::untag_arg(right);
	let result = if unsafe { set_::is_any_set(other) } {
		unsafe { set_::set_is_subset(other, left) }
	} else {
		argument_has_member(left, right, false).map(|found| !found)
	};
	match result {
		Ok(value) => unsafe { super::number::pon_const_bool(c_int::from(value)) },
		Err(message) => null_error(message),
	}
}

fn set_is_disjoint(left: *mut PyObject, right: *mut PyObject) -> *mut PyObject {
	let other = crate::tag::untag_arg(right);
	let result = if unsafe { set_::is_any_set(other) } {
		sets_are_disjoint(left, other)
	} else {
		argument_has_member(left, right, true).map(|found| !found)
	};
	match result {
		Ok(value) => unsafe { super::number::pon_const_bool(c_int::from(value)) },
		Err(message) => null_error(message),
	}
}

fn sets_are_disjoint(left: *mut PyObject, right: *mut PyObject) -> Result<bool, String> {
	let _guard = crate::sync::begin_critical_section2(left, right);
	let (shorter, longer) = if unsafe { set_::set_len(right)? > set_::set_len(left)? } {
		(left, right)
	} else {
		(right, left)
	};
	for (item, hash) in unsafe { Elements::of_set(shorter)? }.iter() {
		if unsafe { set_::set_contains_hashed(longer, item, hash)? } {
			return Ok(false);
		}
	}
	Ok(true)
}

unsafe extern "C" fn set_contains_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.__contains__") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.__contains__() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	let _guard = crate::sync::begin_critical_section(args[0]);
	match unsafe { set_::set_contains(args[0], args[1]) } {
		Ok(value) => unsafe { super::number::pon_const_bool(c_int::from(value)) },
		Err(message) => null_error(message),
	}
}

unsafe extern "C" fn set_add_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.add") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.add() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	let result = unsafe { pon_set_add(args[0], args[1]) };
	if result.is_null() { result } else { map_none() }
}

unsafe extern "C" fn set_discard_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.discard") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.discard() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	unsafe { pon_set_discard(args[0], args[1]) }
}

/// Folds one set operation over every `others` operand, starting from the
/// receiver's elements (CPython's variadic `union(*others)` family).
/// A new set holding the fold of `op` over the receiver and every operand;
/// zero operands yield a shallow copy (CPython `s.union()`).
fn set_method_folded_result(
	receiver: *mut PyObject,
	others: &[*mut PyObject],
	op: DictViewSetOp,
) -> *mut PyObject {
	let elements = if matches!(op, DictViewSetOp::Intersection) {
		others
			.iter()
			.try_fold(Operand::Set(receiver), |left, &other| {
				Ok(Operand::Elements(intersect(left, other)?))
			})
			.and_then(Operand::into_elements)
	} else {
		others
			.iter()
			.try_fold(unsafe { Elements::of_set(receiver) }, |left, &other| {
				Ok(combine(left?, other, op, false))
			})
			.and_then(|elements| elements)
	};
	match elements {
		Ok(elements) => build_set(unsafe { frozenset::is_frozenset(receiver) }, elements),
		Err(message) => null_error(message),
	}
}

unsafe extern "C" fn set_union_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.union") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.is_empty() {
		return raise_map_type_error("set.union() expected a set receiver".to_owned());
	}
	set_method_folded_result(args[0], &args[1..], DictViewSetOp::Union)
}

unsafe extern "C" fn set_intersection_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.intersection") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.is_empty() {
		return raise_map_type_error("set.intersection() expected a set receiver".to_owned());
	}
	set_method_folded_result(args[0], &args[1..], DictViewSetOp::Intersection)
}

unsafe extern "C" fn set_difference_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.difference") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.is_empty() {
		return raise_map_type_error("set.difference() expected a set receiver".to_owned());
	}
	set_method_folded_result(args[0], &args[1..], DictViewSetOp::Difference)
}

/// Gives `set` the elements `new`, unless it has changed since `version`.
fn replace_unchanged(
	set: *mut PyObject,
	version: u64,
	new: Elements,
) -> Result<Option<Elements>, String> {
	let _guard = crate::sync::begin_critical_section(set);
	if unsafe { set_::set_ref(set)? }.version != version {
		return Ok(Some(new));
	}
	unsafe { set_::replace_elements(set, new)? };
	Ok(None)
}

fn remove_elements(set: *mut PyObject, elements: &Elements) -> Result<(), String> {
	for (item, hash) in elements.iter() {
		let _guard = crate::sync::begin_critical_section(set);
		unsafe { set_::set_remove_hashed(set, item, hash)? };
	}
	Ok(())
}

/// Removing one element moves all the elements after it, so more than this many
/// are removed by storing the other ones anew.
const REMOVE_SINGLY: usize = 8;

/// Whether `items` seem to have more than [`REMOVE_SINGLY`] elements of `set`.
fn removes_many(set: *mut PyObject, items: &Elements) -> Result<bool, String> {
	Ok(items.len() > REMOVE_SINGLY
		&& unsafe { set_::known_hashes(set, items, REMOVE_SINGLY + 1)? } > REMOVE_SINGLY)
}

/// Keeps the elements of `set` that are in all of `others`, and those that are
/// added meanwhile.
unsafe fn set_intersection_update(
	set: *mut PyObject,
	others: &[*mut PyObject],
) -> Result<(), String> {
	let (before, version) = unsafe { Elements::of_set_version(set)? };
	let kept = others
		.iter()
		.try_fold(Operand::Elements(before.clone()), |left, &other| {
			Ok::<_, String>(Operand::Elements(intersect(left, other)?))
		})?
		.into_elements()?;
	if let Some(mut kept) = replace_unchanged(set, version, kept)? {
		let dropped = before.filter(|item, hash| Ok(!unsafe { kept.contains(item, hash)? }))?;
		remove_elements(set, &dropped)?;
	}
	Ok(())
}

/// Removes the elements of a set or of `items`, and keeps those that are added
/// meanwhile.
fn set_difference_update(set: *mut PyObject, other: &Operand) -> Result<(), String> {
	let copy;
	let items = match other {
		Operand::Elements(items) => items,
		Operand::Set(other) => {
			// A much larger set is searched itself.
			if unsafe { set_::set_len(*other)? / 8 > set_::set_len(set)? } {
				let (before, version) = unsafe { Elements::of_set_version(set)? };
				let kept = subtract_set(before, *other, true)?;
				if replace_unchanged(set, version, kept)?.is_none() {
					return Ok(());
				}
			}
			copy = unsafe { Elements::of_set(*other)? };
			&copy
		},
	};
	if removes_many(set, items)? {
		let (before, version) = unsafe { Elements::of_set_version(set)? };
		let kept = unsafe { before.without(items)? };
		if replace_unchanged(set, version, kept)?.is_none() {
			return Ok(());
		}
	}
	remove_elements(set, items)
}

/// `set -= iterable`. If reading the iterable fails, the elements read before
/// are removed all the same, as in CPython.
fn set_difference_update_iterable(
	set: *mut PyObject,
	iterable: *mut PyObject,
) -> Result<(), String> {
	let mut items = Elements::default();
	let read = hash_argument(iterable, false, &mut |item, hash| {
		items.push(item, hash);
		Ok(())
	});
	let items = Operand::Elements(items);
	let Err(message) = read else {
		return set_difference_update(set, &items);
	};
	// Comparisons must not run with the exception pending.
	let exception = super::exc::pending_exception_object();
	crate::thread_state::pon_err_clear();
	set_difference_update(set, &items)?;
	if let Some(exception) = exception {
		super::exc::restore_exception(exception);
	}
	Err(message)
}

/// Keeps the elements that are in only one of `set` and `other`, and applies
/// the change to what `set` is by then.
fn set_symmetric_difference_update(set: *mut PyObject, other: &Elements) -> Result<(), String> {
	if removes_many(set, other)? {
		let (before, version) = unsafe { Elements::of_set_version(set)? };
		let (rest, missing) = unsafe { before.split(other)? };
		if replace_unchanged(set, version, rest.append(&missing))?.is_none() {
			return Ok(());
		}
	}
	for (item, hash) in other.iter() {
		let _guard = crate::sync::begin_critical_section(set);
		if !unsafe { set_::set_remove_hashed(set, item, hash)? } {
			unsafe { set_::set_add_hashed(set, item, hash)? };
		}
	}
	Ok(())
}

/// `set.intersection_update(*others)`: in-place variadic intersection.
unsafe extern "C" fn set_intersection_update_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.intersection_update") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.is_empty() {
		return raise_map_type_error("set.intersection_update() expected a set receiver".to_owned());
	}
	match unsafe { set_intersection_update(args[0], &args[1..]) } {
		Ok(()) => map_none(),
		Err(message) => null_error(message),
	}
}

unsafe extern "C" fn set_difference_update_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.difference_update") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.is_empty() {
		return raise_map_type_error(
			"set.difference_update() expected at least 1 argument".to_owned(),
		);
	}
	for &other in &args[1..] {
		let result = match set_argument(other) {
			Some(other) => set_difference_update(args[0], &Operand::Set(other)),
			None => set_difference_update_iterable(args[0], other),
		};
		if let Err(message) = result {
			return null_error(message);
		}
	}
	map_none()
}

unsafe extern "C" fn set_symmetric_difference_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.symmetric_difference") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.symmetric_difference() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	// The argument is read before the receiver, which that may change.
	let elements = distinct_argument(args[1], false).and_then(|other| unsafe {
		let (missing, rest) = other.split(&Elements::of_set(args[0])?)?;
		Ok(rest.append(&missing))
	});
	match elements {
		Ok(elements) => build_set(unsafe { frozenset::is_frozenset(args[0]) }, elements),
		Err(message) => null_error(message),
	}
}

unsafe extern "C" fn set_symmetric_difference_update_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.symmetric_difference_update") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.symmetric_difference_update() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	let result = hashed_elements(args[1])
		.unwrap_or_else(|| distinct_argument(args[1], false))
		.and_then(|other| set_symmetric_difference_update(args[0], &other));
	if let Err(message) = result {
		return null_error(message);
	}
	map_none()
}

unsafe extern "C" fn set_update_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.update") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.is_empty() {
		return raise_map_type_error("set.update() expected at least 1 argument".to_owned());
	}
	for iterable in &args[1..] {
		if let Some(elements) = hashed_elements(*iterable) {
			// All elements that it has now, even if some are removed meanwhile.
			let result = elements.and_then(|elements| {
				for (item, hash) in elements.iter() {
					let _guard = crate::sync::begin_critical_section(args[0]);
					unsafe { set_::set_add_hashed(args[0], item, hash)? };
				}
				Ok(())
			});
			if let Err(message) = result {
				return null_error(message);
			}
			continue;
		}
		if unsafe { pon_set_update(args[0], *iterable) }.is_null() {
			return ptr::null_mut();
		}
	}
	map_none()
}

unsafe extern "C" fn set_issubset_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.issubset") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.issubset() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	set_is_subset(args[0], args[1])
}

unsafe extern "C" fn set_issuperset_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.issuperset") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.issuperset() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	set_is_superset(args[0], args[1])
}

unsafe extern "C" fn set_isdisjoint_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.isdisjoint") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.isdisjoint() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	set_is_disjoint(args[0], args[1])
}

/// `set.__reduce__` / `set.__reduce_ex__(protocol)` — CPython `set_reduce`
/// shape adapted to pon: `(builtins.set, (list(self),), None)`.  The default
/// `object.__reduce_ex__` machinery would rebuild through `set.__new__` as a
/// bare allocation without native set storage (crashes `copy.deepcopy` of
/// sets, which Cython's compiler relies on); reconstructing through the
/// builtin constructor round-trips both flavors.
unsafe extern "C" fn set_reduce_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.__reduce__") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	// Zero args for `__reduce__`, one (the protocol) for `__reduce_ex__`.
	if args.is_empty() || args.len() > 2 {
		return raise_map_type_error(format!(
			"set.__reduce__() expected at most 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	let receiver = args[0];
	let entries = {
		let _guard = crate::sync::begin_critical_section(receiver);
		match unsafe { set_::entries_snapshot(receiver) } {
			Ok(entries) => entries,
			Err(message) => return null_error(message),
		}
	};
	let constructor_name = if unsafe { frozenset::is_frozenset(receiver) } {
		"frozenset"
	} else {
		"set"
	};
	let Some(constructor) = super::runtime_global(crate::intern::intern(constructor_name)) else {
		return null_error(format!("builtin {constructor_name} constructor is not installed"));
	};
	let mut items = entries;
	let items_ptr = if items.is_empty() {
		core::ptr::null_mut()
	} else {
		items.as_mut_ptr()
	};
	let list = unsafe { crate::abi::seq::pon_build_list(items_ptr, items.len()) };
	if list.is_null() {
		return core::ptr::null_mut();
	}
	let mut ctor_args = [list];
	let ctor_tuple = unsafe { crate::abi::seq::pon_build_tuple(ctor_args.as_mut_ptr(), 1) };
	if ctor_tuple.is_null() {
		return core::ptr::null_mut();
	}
	let none = unsafe { super::pon_none() };
	let mut reduce_parts = [constructor, ctor_tuple, none];
	unsafe { crate::abi::seq::pon_build_tuple(reduce_parts.as_mut_ptr(), 3) }
}
unsafe extern "C" fn set_copy_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.copy") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"set.copy() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	let receiver = args[0];
	// CPython returns the receiver itself for exact frozensets.
	if unsafe { frozenset::is_frozenset(receiver) } {
		return receiver;
	}
	copy_set(receiver, false)
}

/// Explicit `s.__iter__()` lookup (configparser-style direct dunder calls);
/// same iterator as the `tp_iter` slot.
unsafe extern "C" fn set_iter_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.__iter__") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"set.__iter__() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	unsafe { pon_set_iter(args[0]) }
}

unsafe extern "C" fn set_remove_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.remove") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 2 {
		return raise_map_type_error(format!(
			"set.remove() expected 1 argument, got {}",
			args.len().saturating_sub(1)
		));
	}
	let _guard = crate::sync::begin_critical_section(args[0]);
	match unsafe { set_::set_remove(args[0], args[1]) } {
		Ok(true) => map_none(),
		Ok(false) => raise_key_error(args[1]),
		Err(message) => null_error(message),
	}
}

unsafe extern "C" fn set_pop_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.pop") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"set.pop() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	let _guard = crate::sync::begin_critical_section(args[0]);
	match unsafe { set_::set_pop(args[0]) } {
		Ok(Some(value)) => value,
		Ok(None) => {
			let message = "pop from an empty set";
			let message = unsafe { crate::abi::pon_const_str(message.as_ptr(), message.len()) };
			raise_key_error(message)
		},
		Err(message) => null_error(message),
	}
}

unsafe extern "C" fn set_clear_method_trampoline(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match map_method_args(argv, argc, "set.clear") {
		Ok(args) => args,
		Err(message) => return null_error(message),
	};
	if args.len() != 1 {
		return raise_map_type_error(format!(
			"set.clear() expected 0 arguments, got {}",
			args.len().saturating_sub(1)
		));
	}
	let _guard = crate::sync::begin_critical_section(args[0]);
	match unsafe { set_::set_clear(args[0]) } {
		Ok(()) => map_none(),
		Err(message) => null_error(message),
	}
}

type SetNativeEntry = unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject;

fn set_type_receiver_name(receiver: *mut PyObject) -> String {
	if receiver.is_null() {
		return "NULL".to_owned();
	}
	if !crate::tag::is_heap(receiver) {
		return "object".to_owned();
	}
	let ty = unsafe { (*receiver).ob_type };
	if ty.is_null() {
		"object".to_owned()
	} else {
		unsafe { (*ty).name().to_owned() }
	}
}

fn exact_builtin_set_receiver(receiver: *mut PyObject, owner: &str) -> bool {
	if receiver.is_null() || !crate::tag::is_heap(receiver) {
		return false;
	}
	let type_type = super::runtime_type_type();
	if type_type.is_null() {
		return false;
	}
	let expected = match owner {
		"set" => set_::set_type(type_type),
		"frozenset" => frozenset::frozenset_type(type_type),
		_ => ptr::null_mut(),
	};
	!expected.is_null() && unsafe { (*receiver).ob_type == expected.cast_const() }
}

fn ensure_builtin_set_type_receiver(
	argv: *mut *mut PyObject,
	argc: usize,
	owner: &str,
	method: &str,
) -> Result<(), *mut PyObject> {
	if argv.is_null() && argc != 0 {
		return Err(null_error(format!("{owner}.{method} received a NULL argv pointer")));
	}
	if argc == 0 {
		return Err(raise_map_type_error(format!(
			"unbound method {owner}.{method}() needs an argument"
		)));
	}
	let receiver = crate::tag::untag_arg(unsafe { *argv });
	if receiver.is_null() {
		return Err(ptr::null_mut());
	}
	if exact_builtin_set_receiver(receiver, owner) {
		return Ok(());
	}
	let got = set_type_receiver_name(receiver);
	Err(raise_map_type_error(format!(
		"descriptor '{method}' for '{owner}' objects doesn't apply to a '{got}' object"
	)))
}

fn call_checked_set_type_method(
	argv: *mut *mut PyObject,
	argc: usize,
	owner: &str,
	method: &str,
	entry: SetNativeEntry,
) -> *mut PyObject {
	if let Err(raised) = ensure_builtin_set_type_receiver(argv, argc, owner, method) {
		return raised;
	}
	unsafe { entry(argv, argc) }
}

macro_rules! checked_set_type_method {
	($wrapper:ident, $owner:literal, $method:literal, $entry:ident) => {
		unsafe extern "C" fn $wrapper(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
			call_checked_set_type_method(argv, argc, $owner, $method, $entry)
		}
	};
}

checked_set_type_method!(set_type_add_method_trampoline, "set", "add", set_add_method_trampoline);
checked_set_type_method!(
	set_type_discard_method_trampoline,
	"set",
	"discard",
	set_discard_method_trampoline
);
checked_set_type_method!(
	set_type_union_method_trampoline,
	"set",
	"union",
	set_union_method_trampoline
);
checked_set_type_method!(
	set_type_intersection_method_trampoline,
	"set",
	"intersection",
	set_intersection_method_trampoline
);
checked_set_type_method!(
	set_type_intersection_update_method_trampoline,
	"set",
	"intersection_update",
	set_intersection_update_method_trampoline
);
checked_set_type_method!(
	set_type_difference_method_trampoline,
	"set",
	"difference",
	set_difference_method_trampoline
);
checked_set_type_method!(
	set_type_difference_update_method_trampoline,
	"set",
	"difference_update",
	set_difference_update_method_trampoline
);
checked_set_type_method!(
	set_type_symmetric_difference_method_trampoline,
	"set",
	"symmetric_difference",
	set_symmetric_difference_method_trampoline
);
checked_set_type_method!(
	set_type_symmetric_difference_update_method_trampoline,
	"set",
	"symmetric_difference_update",
	set_symmetric_difference_update_method_trampoline
);
checked_set_type_method!(
	set_type_update_method_trampoline,
	"set",
	"update",
	set_update_method_trampoline
);
checked_set_type_method!(
	set_type_issubset_method_trampoline,
	"set",
	"issubset",
	set_issubset_method_trampoline
);
checked_set_type_method!(
	set_type_issuperset_method_trampoline,
	"set",
	"issuperset",
	set_issuperset_method_trampoline
);
checked_set_type_method!(
	set_type_isdisjoint_method_trampoline,
	"set",
	"isdisjoint",
	set_isdisjoint_method_trampoline
);
checked_set_type_method!(
	set_type_contains_method_trampoline,
	"set",
	"__contains__",
	set_contains_method_trampoline
);
checked_set_type_method!(
	set_type_copy_method_trampoline,
	"set",
	"copy",
	set_copy_method_trampoline
);
checked_set_type_method!(
	set_type_remove_method_trampoline,
	"set",
	"remove",
	set_remove_method_trampoline
);
checked_set_type_method!(
	set_type_clear_method_trampoline,
	"set",
	"clear",
	set_clear_method_trampoline
);
checked_set_type_method!(set_type_pop_method_trampoline, "set", "pop", set_pop_method_trampoline);

checked_set_type_method!(
	frozenset_type_union_method_trampoline,
	"frozenset",
	"union",
	set_union_method_trampoline
);
checked_set_type_method!(
	frozenset_type_intersection_method_trampoline,
	"frozenset",
	"intersection",
	set_intersection_method_trampoline
);
checked_set_type_method!(
	frozenset_type_difference_method_trampoline,
	"frozenset",
	"difference",
	set_difference_method_trampoline
);
checked_set_type_method!(
	frozenset_type_symmetric_difference_method_trampoline,
	"frozenset",
	"symmetric_difference",
	set_symmetric_difference_method_trampoline
);
checked_set_type_method!(
	frozenset_type_issubset_method_trampoline,
	"frozenset",
	"issubset",
	set_issubset_method_trampoline
);
checked_set_type_method!(
	frozenset_type_issuperset_method_trampoline,
	"frozenset",
	"issuperset",
	set_issuperset_method_trampoline
);
checked_set_type_method!(
	frozenset_type_isdisjoint_method_trampoline,
	"frozenset",
	"isdisjoint",
	set_isdisjoint_method_trampoline
);
checked_set_type_method!(
	frozenset_type_contains_method_trampoline,
	"frozenset",
	"__contains__",
	set_contains_method_trampoline
);
checked_set_type_method!(
	frozenset_type_copy_method_trampoline,
	"frozenset",
	"copy",
	set_copy_method_trampoline
);

fn builtin_set_type_kind(ty: *mut PyType) -> Option<&'static str> {
	if ty.is_null() {
		return None;
	}
	let type_type = super::runtime_type_type();
	if type_type.is_null() {
		return None;
	}
	if ty == set_::set_type(type_type) {
		Some("set")
	} else if ty == frozenset::frozenset_type(type_type) {
		Some("frozenset")
	} else {
		None
	}
}

fn builtin_set_type_entry(kind: &str, name: &str) -> Option<SetNativeEntry> {
	match (kind, name) {
		("set", "add") => Some(set_type_add_method_trampoline),
		("set", "discard") => Some(set_type_discard_method_trampoline),
		("set", "union") => Some(set_type_union_method_trampoline),
		("set", "intersection") => Some(set_type_intersection_method_trampoline),
		("set", "intersection_update") => Some(set_type_intersection_update_method_trampoline),
		("set", "difference") => Some(set_type_difference_method_trampoline),
		("set", "difference_update") => Some(set_type_difference_update_method_trampoline),
		("set", "symmetric_difference") => Some(set_type_symmetric_difference_method_trampoline),
		("set", "symmetric_difference_update") => {
			Some(set_type_symmetric_difference_update_method_trampoline)
		},
		("set", "update") => Some(set_type_update_method_trampoline),
		("set", "issubset") => Some(set_type_issubset_method_trampoline),
		("set", "issuperset") => Some(set_type_issuperset_method_trampoline),
		("set", "isdisjoint") => Some(set_type_isdisjoint_method_trampoline),
		("set", "__contains__") => Some(set_type_contains_method_trampoline),
		("set", "copy") => Some(set_type_copy_method_trampoline),
		("set", "remove") => Some(set_type_remove_method_trampoline),
		("set", "clear") => Some(set_type_clear_method_trampoline),
		("set", "pop") => Some(set_type_pop_method_trampoline),
		("frozenset", "union") => Some(frozenset_type_union_method_trampoline),
		("frozenset", "intersection") => Some(frozenset_type_intersection_method_trampoline),
		("frozenset", "difference") => Some(frozenset_type_difference_method_trampoline),
		("frozenset", "symmetric_difference") => {
			Some(frozenset_type_symmetric_difference_method_trampoline)
		},
		("frozenset", "issubset") => Some(frozenset_type_issubset_method_trampoline),
		("frozenset", "issuperset") => Some(frozenset_type_issuperset_method_trampoline),
		("frozenset", "isdisjoint") => Some(frozenset_type_isdisjoint_method_trampoline),
		("frozenset", "__contains__") => Some(frozenset_type_contains_method_trampoline),
		("frozenset", "copy") => Some(frozenset_type_copy_method_trampoline),
		_ => None,
	}
}

/// Type-level fallback for `set.union` / `frozenset.union`-style unbound
/// native methods.  It is intentionally NOT installed into `tp_dict`: exact
/// builtin type receivers get a first-class callable after ordinary
/// type-attribute resolution has missed, while heap/user classes named like a
/// builtin are left untouched.
pub(crate) unsafe fn builtin_set_type_method(ty: *mut PyType, name_id: u32) -> *mut PyObject {
	let Some(kind) = builtin_set_type_kind(ty) else {
		return ptr::null_mut();
	};
	let Some(name) = crate::intern::resolve(name_id) else {
		return ptr::null_mut();
	};
	let Some(entry) = builtin_set_type_entry(kind, &name) else {
		return ptr::null_mut();
	};
	let function = unsafe {
		super::pon_make_function(entry as *const u8, crate::builtins::variadic_arity(), name_id)
	};
	if !function.is_null() {
		crate::types::function::mark_native_method_descriptor(function);
	}
	function
}

/// Returns a bound set method object for attribute lookup.
pub unsafe fn pon_set_bound_method(set: *mut PyObject, name: &str) -> *mut PyObject {
	match name {
		"add" => alloc_bound_native_method(set, name, set_add_method_trampoline),
		"discard" => alloc_bound_native_method(set, name, set_discard_method_trampoline),
		"union" => alloc_bound_native_method(set, name, set_union_method_trampoline),
		"intersection" => alloc_bound_native_method(set, name, set_intersection_method_trampoline),
		"intersection_update" => {
			alloc_bound_native_method(set, name, set_intersection_update_method_trampoline)
		},
		"difference" => alloc_bound_native_method(set, name, set_difference_method_trampoline),
		"difference_update" => {
			alloc_bound_native_method(set, name, set_difference_update_method_trampoline)
		},
		"symmetric_difference" => {
			alloc_bound_native_method(set, name, set_symmetric_difference_method_trampoline)
		},
		"symmetric_difference_update" => {
			alloc_bound_native_method(set, name, set_symmetric_difference_update_method_trampoline)
		},
		"update" => alloc_bound_native_method(set, name, set_update_method_trampoline),
		"issubset" => alloc_bound_native_method(set, name, set_issubset_method_trampoline),
		"issuperset" => alloc_bound_native_method(set, name, set_issuperset_method_trampoline),
		"isdisjoint" => alloc_bound_native_method(set, name, set_isdisjoint_method_trampoline),
		"__contains__" => alloc_bound_native_method(set, name, set_contains_method_trampoline),
		"__iter__" => alloc_bound_native_method(set, name, set_iter_method_trampoline),
		"copy" => alloc_bound_native_method(set, name, set_copy_method_trampoline),
		"remove" => alloc_bound_native_method(set, name, set_remove_method_trampoline),
		"clear" => alloc_bound_native_method(set, name, set_clear_method_trampoline),
		"pop" => alloc_bound_native_method(set, name, set_pop_method_trampoline),
		"__reduce__" | "__reduce_ex__" => {
			alloc_bound_native_method(set, name, set_reduce_method_trampoline)
		},
		_ => crate::descr::native_instance_surface_attr(set, name),
	}
}

/// Hashes a frozenset. Returns `-1` on error with a thread-state error set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_frozenset_hash(object: *mut PyObject) -> isize {
	crate::untag_prelude!(err = -1; object);
	match catch_unwind(AssertUnwindSafe(|| unsafe { frozenset::frozenset_hash_value(object) })) {
		Ok(Ok(hash)) => hash,
		Ok(Err(message)) => {
			pon_err_set(message);
			-1
		},
		Err(_) => {
			pon_err_set("runtime helper panicked");
			-1
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		abi::{pon_const_int, pon_runtime_init},
		thread_state::test_state_lock,
	};

	#[test]
	fn map_set_sync_mutator_paths_compile_and_update_state() {
		let _guard = test_state_lock();
		unsafe {
			assert_eq!(pon_runtime_init(), 0);

			let key = pon_const_int(1);
			let value = pon_const_int(2);
			let mut pairs = [key, value];
			let dict = pon_build_map(pairs.as_mut_ptr(), 1);
			assert!(!dict.is_null());

			let new_value = pon_const_int(3);
			assert_eq!(pon_map_insert(dict, key, new_value), dict);
			let loaded = pon_dict_get_item(dict, key);
			assert!(!loaded.is_null());
			assert_eq!(crate::types::int::to_i64(loaded), Some(3));

			let default_key = pon_const_int(4);
			let default_value = pon_const_int(5);
			let inserted_default = pon_dict_setdefault(dict, default_key, default_value);
			assert!(!inserted_default.is_null());
			assert_eq!(crate::types::int::to_i64(inserted_default), Some(5));
			let popped_default = pon_dict_pop(dict, default_key, ptr::null_mut());
			assert!(!popped_default.is_null());
			assert_eq!(crate::types::int::to_i64(popped_default), Some(5));

			let set = pon_build_set(ptr::null_mut(), 0);
			assert!(!set.is_null());
			assert_eq!(pon_set_add(set, key), set);
			assert_eq!(set_::entries_snapshot(set).expect("set entries").len(), 1);
		}
	}
}
