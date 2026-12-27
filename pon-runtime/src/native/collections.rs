//! Native `_collections`: `deque` + `defaultdict` (WS-IMPORT: `contextlib` /
//! `pprint` -> `unittest`).
//!
//! The vendored `Lib/collections/__init__.py` guards every `_collections`
//! import with `try/except ImportError`.  Only two names lack a pure-Python
//! fallback and are hard requirements by downstream modules: `deque`
//! (`contextlib` does `from collections import deque` at module scope) and
//! `defaultdict` (`pprint` reads `collections.defaultdict` at import).  The
//! `OrderedDict`/`_tuplegetter`/`_count_elements` accelerators stay absent —
//! the except-ImportError arms in `collections/__init__.py` cover them.
//!
//! The deque is a `VecDeque` behind a small lock of its own: `maxlen` discards
//! from the opposite end on `append`/`appendleft`, and a change counter lets
//! iteration and searches notice a deque that changed under them, both like
//! CPython.
//!
//! `defaultdict` is a real dict-layout heap class built over the
//! dict-subclass substrate (`PyDictSubclassInstance`): instances inherit the
//! whole native dict protocol, `default_factory` lives in the instance
//! attribute dict, and the factory fires through the `__missing__` hook in
//! `pon_dict_get_item`'s miss path (CPython `dict_subscript` parity).

use core::{cell::Cell, ffi::c_int};
use std::{
	collections::VecDeque,
	mem, ptr,
	sync::{
		LazyLock, Mutex, MutexGuard, PoisonError,
		atomic::{AtomicUsize, Ordering},
	},
};

use pon_gc::{GcTypeInfo, TypeId};

use super::{builtins_mod::VARIADIC_ARITY, install_module};
use crate::{
	abi,
	abstract_op::{RICH_EQ, RICH_NE},
	intern::intern,
	object::{PyObject, PyObjectHeader, PySequenceMethods, PyType},
	rooted::Rooted,
	thread_state::pon_err_clear,
	types::{exc::ExceptionKind, set_, type_::unicode_text},
};

type BuiltinFn = unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject;

// ---------------------------------------------------------------------------
// Layouts

/// GC type id of [`PyDeque`].
pub const TYPE_ID_DEQUE: TypeId = TypeId(45);
/// GC type id of [`PyDequeIter`].
pub const TYPE_ID_DEQUE_ITER: TypeId = TypeId(46);

#[repr(C)]
struct PyDeque {
	ob_base: PyObjectHeader,
	state:   Mutex<DequeState>,
	maxlen:  Option<usize>,
}

/// What a deque's lock protects.
///
/// Hold the lock only for plain memory work: never while calling Python,
/// allocating an object or raising. Its holder then never waits for a
/// collection, so the collector can take it to trace the entries.
struct DequeState {
	entries: VecDeque<*mut PyObject>,
	/// Counts changes to which entries there are or to their order.
	version: usize,
}

thread_local! {
	/// Counts the changes this thread made to any deque.
	static OWN_CHANGES: Cell<usize> = const { Cell::new(0) };
}

impl PyDeque {
	fn lock(&self) -> MutexGuard<'_, DequeState> {
		self.state.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// Appends on one side; a full deque drops an entry from the other.
	fn push(&self, value: *mut PyObject, left: bool) {
		self.lock().push(value, left, self.maxlen);
	}
}

impl DequeState {
	/// Every change to which entries there are, or to their order, calls this.
	fn changed(&mut self) {
		self.version = self.version.wrapping_add(1);
		OWN_CHANGES.set(OWN_CHANGES.get().wrapping_add(1));
	}

	fn push(&mut self, value: *mut PyObject, left: bool, maxlen: Option<usize>) {
		self.changed();
		if maxlen == Some(0) {
			return;
		}
		let full = maxlen.is_some_and(|maxlen| self.entries.len() >= maxlen);
		if left {
			if full {
				self.entries.pop_back();
			}
			self.entries.push_front(value);
		} else {
			if full {
				self.entries.pop_front();
			}
			self.entries.push_back(value);
		}
	}
}

/// The entries of a deque at one moment, for code that calls Python on them.
///
/// Changes by other threads do not disturb such a search, so it needs no
/// retries. Only a comparison that itself changes the deque is an error, as in
/// CPython.
struct Snapshot<'a> {
	/// Dropped before the entries it points at.
	_roots:      abi::ScopedRootsGuard,
	deque:       &'a PyDeque,
	entries:     Box<Vec<*mut PyObject>>,
	version:     usize,
	own_changes: usize,
}

impl<'a> Snapshot<'a> {
	fn new(deque: &'a PyDeque) -> Self {
		let (entries, version) = {
			let state = deque.lock();
			(state.entries.iter().copied().collect::<Vec<_>>(), state.version)
		};
		// Boxed for the stable address that `scoped_roots` needs.
		let entries = Box::new(entries);
		let _roots = abi::scoped_roots(&raw const *entries);
		Self { _roots, deque, entries, version, own_changes: OWN_CHANGES.get() }
	}

	/// Whether this thread has changed the deque since the snapshot. Another
	/// thread's change counts as well if this thread changed any deque.
	fn changed_here(&self) -> bool {
		OWN_CHANGES.get() != self.own_changes && self.deque.lock().version != self.version
	}
}

/// The entries of `object`, all from one moment, if it is a deque or a set.
pub(crate) fn whole_entries(object: *mut PyObject) -> Option<Rooted<*mut PyObject>> {
	// SAFETY: Callers pass a live object.
	if unsafe { set_::is_any_set(object) } {
		return unsafe { set_::entries_snapshot(object) }.ok();
	}
	// SAFETY: As above.
	let deque = unsafe { as_deque(object) }?;
	Some(deque.lock().entries.iter().copied().collect())
}

/// A private copy of `object` if it is a deque or a set, otherwise `object`:
/// for code that reads a whole iterable in one step while other threads may
/// change it.
pub(crate) fn stable_iterable(object: *mut PyObject) -> *mut PyObject {
	// SAFETY: Callers pass a live object.
	if unsafe { set_::is_set(object) } {
		return abi::map::frozen_copy(object);
	}
	// SAFETY: Callers pass a live object.
	match unsafe { as_deque(object) } {
		Some(deque) => copy_deque(deque),
		None => object,
	}
}

fn copy_deque(deque: &PyDeque) -> *mut PyObject {
	let object = alloc_deque(deque.maxlen);
	if let Some(copy) = unsafe { as_deque(object) } {
		// One lock at a time: only this thread can reach the new deque.
		let entries = deque.lock().entries.clone();
		copy.lock().entries = entries;
	}
	object
}

fn raise_mutated() -> *mut PyObject {
	abi::exc::raise_kind_error_text(ExceptionKind::RuntimeError, "deque mutated during iteration")
}

#[repr(C)]
struct PyDequeIter {
	ob_base:   PyObjectHeader,
	deque:     *mut PyDeque,
	/// Entries still to return. Changed only under the deque's lock.
	remaining: AtomicUsize,
	/// The deque's version when iteration began.
	version:   usize,
	reverse:   bool,
}

// ---------------------------------------------------------------------------
// Types

static DEQUE_SEQUENCE: PySequenceMethods = PySequenceMethods {
	sq_length: Some(deque_len_slot),
	sq_item: Some(deque_item_slot),
	sq_contains: Some(deque_contains_slot),
	..PySequenceMethods::EMPTY
};

static DEQUE_TYPE: LazyLock<usize> = LazyLock::new(|| {
	let mut ty = PyType::new(
		abi::runtime_type_type().cast_const(),
		"collections.deque",
		std::mem::size_of::<PyDeque>(),
	);
	ty.tp_base = abi::runtime_global(intern("object"))
		.map_or(ptr::null_mut(), |object| object.cast::<PyType>());
	ty.tp_new = Some(deque_new);
	ty.tp_getattro = Some(deque_getattro);
	ty.tp_repr = Some(deque_repr);
	ty.tp_str = Some(deque_repr);
	ty.tp_bool = Some(deque_bool);
	ty.tp_iter = Some(deque_iter);
	ty.tp_richcmp = Some(deque_richcmp_slot);
	ty.tp_as_sequence = ptr::addr_of!(DEQUE_SEQUENCE).cast_mut();
	Box::into_raw(Box::new(ty)) as usize
});

static DEQUE_ITER_TYPE: LazyLock<usize> = LazyLock::new(|| {
	let mut ty = PyType::new(
		abi::runtime_type_type().cast_const(),
		"_collections._deque_iterator",
		std::mem::size_of::<PyDequeIter>(),
	);
	ty.tp_new = Some(deque_iter_new);
	ty.tp_iter = Some(identity_iter);
	ty.tp_iternext = Some(deque_iter_next);
	Box::into_raw(Box::new(ty)) as usize
});

static DEQUE_REVERSE_ITER_TYPE: LazyLock<usize> = LazyLock::new(|| {
	let mut ty = PyType::new(
		abi::runtime_type_type().cast_const(),
		"_collections._deque_reverse_iterator",
		std::mem::size_of::<PyDequeIter>(),
	);
	ty.tp_new = Some(deque_iter_new);
	ty.tp_iter = Some(identity_iter);
	ty.tp_iternext = Some(deque_iter_next);
	Box::into_raw(Box::new(ty)) as usize
});

fn deque_type() -> *mut PyType {
	*DEQUE_TYPE as *mut PyType
}

// ---------------------------------------------------------------------------
// Registry (GC roots) and allocation

/// Deques allocated before the GC heap was published (runtime startup).
///
/// Every later deque is a GC allocation: it is found by the stack scan or a
/// container that holds it, its [`trace_deque`] keeps its entries alive, and an
/// unreferenced one is reclaimed by [`finalize_deque`].  A leaked box is
/// invisible to the collector, so this fallback list reports its entries as
/// roots instead.  It stays empty in a running program.
static REGISTRY: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// GC roots held by fallback (leaked-box) deques: every stored entry.
/// Consumed by `crate::abi::collect` while the runtime lock is held; must not
/// re-enter the runtime.
pub(crate) fn gc_held_roots() -> Vec<*mut PyObject> {
	let registry = REGISTRY.lock().unwrap_or_else(|poison| poison.into_inner());
	let mut roots = Vec::new();
	for &object in registry.iter() {
		let deque = object as *mut PyDeque;
		// SAFETY: Registry members are live leaked boxes of PyDeque layout.
		for &entry in &unsafe { &*deque }.lock().entries {
			if !entry.is_null() {
				roots.push(entry);
			}
		}
	}
	roots
}

/// Reports every entry a deque holds to the collector.
unsafe extern "C" fn trace_deque(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	// A finalized deque can still be reached through a stale conservative
	// pointer until a later cycle frees it; its entries are already dropped.
	// SAFETY: Every block of this id begins with an object header.
	if unsafe { (*object.cast::<PyObject>()).ob_type }.is_null() {
		return;
	}
	// SAFETY: Only called for live blocks of `TYPE_ID_DEQUE`, which
	// `alloc_deque` initialized as a `PyDeque`.
	let deque = unsafe { &*object.cast::<PyDeque>() };
	for &entry in &deque.lock().entries {
		if !entry.is_null() && crate::tag::is_heap(entry) {
			visitor(entry.cast::<u8>());
		}
	}
}

/// Drops the Rust-owned entry buffer of a deque the collector is freeing.
unsafe extern "C" fn finalize_deque(object: *mut u8) {
	if object.is_null() {
		return;
	}
	// SAFETY: Only called once for a dead `TYPE_ID_DEQUE` block. The entry
	// buffer is never touched again, and clearing the type makes `trace_deque`
	// and `as_deque` treat the block as torn down if a stale pointer reaches it.
	unsafe {
		ptr::drop_in_place(&raw mut (*object.cast::<PyDeque>()).state);
		(*object.cast::<PyObject>()).ob_type = ptr::null();
	}
}

/// Reports the deque an iterator walks, so a live iterator keeps it alive.
unsafe extern "C" fn trace_deque_iter(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	// SAFETY: Only called for live blocks of `TYPE_ID_DEQUE_ITER`.
	let deque = unsafe { (*object.cast::<PyDequeIter>()).deque };
	if !deque.is_null() {
		visitor(deque.cast::<u8>());
	}
}

/// Allocates an empty deque. Entries are added afterwards, because the
/// collector sees them only once they are in the object.
fn alloc_deque(maxlen: Option<usize>) -> *mut PyObject {
	let state = Mutex::new(DequeState { entries: VecDeque::new(), version: 0 });
	let value = PyDeque { ob_base: PyObjectHeader::new(deque_type()), state, maxlen };
	let info = GcTypeInfo {
		size:     mem::size_of::<PyDeque>(),
		trace:    trace_deque,
		finalize: Some(finalize_deque),
	};
	match crate::abi::try_alloc_gc_object(TYPE_ID_DEQUE, info) {
		Some(block) => {
			let block = block.cast::<PyDeque>();
			// SAFETY: `try_alloc_gc_object` returned a zeroed block of the deque size.
			unsafe { ptr::write(block, value) };
			block.cast::<PyObject>()
		},
		None => {
			let object = Box::into_raw(Box::new(value));
			REGISTRY
				.lock()
				.unwrap_or_else(|poison| poison.into_inner())
				.push(object as usize);
			object.cast::<PyObject>()
		},
	}
}

/// Allocates a deque iterator on the GC heap (leaked box before startup).
fn alloc_deque_iter(iter_type: *mut PyType, deque: *mut PyDeque, reverse: bool) -> *mut PyObject {
	let (remaining, version) = {
		// SAFETY: Callers pass a live deque.
		let state = unsafe { &*deque }.lock();
		(AtomicUsize::new(state.entries.len()), state.version)
	};
	let value =
		PyDequeIter { ob_base: PyObjectHeader::new(iter_type), deque, remaining, version, reverse };
	let info = GcTypeInfo {
		size:     mem::size_of::<PyDequeIter>(),
		trace:    trace_deque_iter,
		finalize: None,
	};
	match crate::abi::try_alloc_gc_object(TYPE_ID_DEQUE_ITER, info) {
		Some(block) => {
			let block = block.cast::<PyDequeIter>();
			// SAFETY: `try_alloc_gc_object` returned a zeroed block of the iterator size.
			unsafe { ptr::write(block, value) };
			block.cast::<PyObject>()
		},
		None => Box::into_raw(Box::new(value)).cast::<PyObject>(),
	}
}

unsafe fn as_deque<'a>(object: *mut PyObject) -> Option<&'a PyDeque> {
	let object = untag(object);
	if object.is_null() {
		return None;
	}
	// SAFETY: A non-NULL heap object carries a live header.
	if unsafe { (*object).ob_type } != deque_type().cast_const() {
		return None;
	}
	// SAFETY: The type check above proved the layout.
	Some(unsafe { &*object.cast::<PyDeque>() })
}

// ---------------------------------------------------------------------------
// Helpers (contextvars idioms)

fn untag(object: *mut PyObject) -> *mut PyObject {
	crate::tag::untag_arg(object)
}

fn fail(message: impl Into<String>) -> *mut PyObject {
	crate::thread_state::pon_err_set(message);
	ptr::null_mut()
}

fn none() -> *mut PyObject {
	// SAFETY: Singleton accessor.
	unsafe { abi::pon_none() }
}

fn alloc_str_object(text: &str) -> *mut PyObject {
	// SAFETY: Runtime allocation helper; NULL on failure with the error set.
	unsafe { abi::pon_const_str(text.as_ptr(), text.len()) }
}

fn raise_type_error(message: &str) -> *mut PyObject {
	abi::exc::raise_kind_error_text(ExceptionKind::TypeError, message)
}

fn raise_index_error(message: &str) -> *mut PyObject {
	abi::exc::raise_kind_error_text(ExceptionKind::IndexError, message)
}

unsafe fn arg_slice<'a>(argv: *mut *mut PyObject, argc: usize) -> Option<&'a [*mut PyObject]> {
	if argc == 0 {
		Some(&[])
	} else if argv.is_null() {
		None
	} else {
		// SAFETY: The caller passed `argc` live argument slots.
		Some(unsafe { std::slice::from_raw_parts(argv, argc) })
	}
}

fn bound_method(receiver: *mut PyObject, name: &str, entry: BuiltinFn) -> *mut PyObject {
	// SAFETY: `entry` is a live builtin entry point with the runtime calling
	// convention.
	let function =
		unsafe { abi::pon_make_function(entry as *const u8, VARIADIC_ARITY, intern(name)) };
	if function.is_null() {
		return ptr::null_mut();
	}
	match crate::types::method::new_bound_method(function, receiver) {
		Ok(method) => method.cast::<PyObject>(),
		Err(message) => fail(message),
	}
}

/// Appends every item of `iterable` to `deque`, on the left or the right.
///
/// Items go in one at a time, as in CPython: the ones before an error stay, a
/// full deque never holds more than `maxlen`, and the collector sees each one.
/// `Err` leaves the exception pending.
fn extend_deque(deque: &PyDeque, iterable: *mut PyObject, left: bool) -> Result<(), ()> {
	if ptr::eq(iterable.cast::<PyDeque>(), deque) {
		let mut state = deque.lock();
		for entry in state.entries.clone() {
			state.push(entry, left, deque.maxlen);
		}
		return Ok(());
	}
	// SAFETY: The caller passes a live object.
	if let Some(source) = unsafe { as_deque(iterable) } {
		// CPython does not count this as a change when nothing can be kept.
		if deque.maxlen == Some(0) {
			return Ok(());
		}
		let source = Snapshot::new(source);
		let mut state = deque.lock();
		for &entry in source.entries.iter() {
			state.push(entry, left, deque.maxlen);
		}
		return Ok(());
	}
	let iterable = stable_iterable(iterable);
	// SAFETY: Iterator helpers follow the NULL-sentinel error contract.
	let iterator = unsafe { abi::pon_get_iter(iterable, ptr::null_mut()) };
	if iterator.is_null() {
		return Err(());
	}
	loop {
		// SAFETY: `iterator` is live; NULL signals exhaustion or error.
		let item = unsafe { abi::pon_iter_next(iterator, ptr::null_mut()) };
		if item.is_null() {
			// `pon_iter_next` signals exhaustion by raising a StopIteration.
			if abi::exc::pending_exception_is("StopIteration") {
				pon_err_clear();
			} else if crate::thread_state::pon_err_occurred() {
				return Err(());
			}
			return Ok(());
		}
		// As above, nothing changes when nothing can be kept.
		if deque.maxlen != Some(0) {
			deque.push(untag(item), left);
		}
	}
}

// ---------------------------------------------------------------------------
// deque slots

unsafe extern "C" fn deque_new(
	_cls: *mut PyType,
	args: *mut PyObject,
	kwargs: *mut PyObject,
) -> *mut PyObject {
	let positional = match unsafe { crate::types::type_::positional_args_from_object(args) } {
		Ok(positional) => positional,
		Err(message) => return fail(message),
	};
	if positional.len() > 2 {
		return raise_type_error("deque() takes at most 2 arguments");
	}
	let mut iterable = positional.first().copied().map(untag);
	let mut maxlen_obj = positional.get(1).copied().map(untag);
	if !kwargs.is_null() {
		let entries = match unsafe { crate::types::dict::dict_entries_snapshot(kwargs) } {
			Ok(entries) => entries,
			Err(message) => return fail(message),
		};
		for entry in entries {
			match unsafe { unicode_text(untag(entry.key)) } {
				Some("iterable") => iterable = Some(untag(entry.value)),
				Some("maxlen") => maxlen_obj = Some(untag(entry.value)),
				Some(other) => {
					return raise_type_error(&format!(
						"deque() got an unexpected keyword argument '{other}'"
					));
				},
				None => return raise_type_error("deque() keywords must be strings"),
			}
		}
	}
	let maxlen = match maxlen_obj {
		None => None,
		Some(value) if value == none() => None,
		Some(value) => match int_of(value) {
			Some(maxlen) if maxlen >= 0 => Some(maxlen as usize),
			Some(_) => {
				return abi::exc::raise_kind_error_text(
					ExceptionKind::ValueError,
					"maxlen must be non-negative",
				);
			},
			None => return raise_type_error("an integer is required"),
		},
	};
	let object = alloc_deque(maxlen);
	if let (Some(deque), Some(iterable)) = (unsafe { as_deque(object) }, iterable)
		&& iterable != none()
		&& extend_deque(deque, iterable, false).is_err()
	{
		return ptr::null_mut();
	}
	object
}

fn int_of(object: *mut PyObject) -> Option<i64> {
	unsafe { crate::types::int::to_i64(object) }
}

unsafe extern "C" fn deque_getattro(object: *mut PyObject, name: *mut PyObject) -> *mut PyObject {
	let Some(name_text) = (unsafe { unicode_text(untag(name)) }) else {
		return fail("attribute name must be str");
	};
	let Some(deque) = (unsafe { as_deque(object) }) else {
		return fail("deque receiver is invalid");
	};
	match name_text {
		"maxlen" => match deque.maxlen {
			// SAFETY: Runtime allocation helper.
			Some(maxlen) => unsafe { abi::pon_const_int(maxlen as i64) },
			None => none(),
		},
		"append" => bound_method(object, name_text, deque_append_method),
		"appendleft" => bound_method(object, name_text, deque_appendleft_method),
		"extend" => bound_method(object, name_text, deque_extend_method),
		"extendleft" => bound_method(object, name_text, deque_extendleft_method),
		"pop" => bound_method(object, name_text, deque_pop_method),
		"popleft" => bound_method(object, name_text, deque_popleft_method),
		"clear" => bound_method(object, name_text, deque_clear_method),
		"copy" => bound_method(object, name_text, deque_copy_method),
		"count" => bound_method(object, name_text, deque_count_method),
		"index" => bound_method(object, name_text, deque_index_method),
		"remove" => bound_method(object, name_text, deque_remove_method),
		"rotate" => bound_method(object, name_text, deque_rotate_method),
		"__reversed__" => bound_method(object, name_text, deque_reversed_method),
		// SAFETY: Raise helper with the interned attribute name.
		_ => unsafe { abi::exc::pon_raise_attribute_error(object, intern(name_text)) },
	}
}

unsafe extern "C" fn deque_repr(object: *mut PyObject) -> *mut PyObject {
	let Some(deque) = (unsafe { as_deque(object) }) else {
		return fail("deque receiver is invalid");
	};
	let Some(_guard) = super::builtins_mod::ReprGuard::enter(object) else {
		return alloc_str_object("[...]");
	};
	let mut out = String::from("deque([");
	// A snapshot: an element's `__repr__` may change the deque.
	let snapshot = Snapshot::new(deque);
	for (index, &entry) in snapshot.entries.iter().enumerate() {
		if index > 0 {
			out.push_str(", ");
		}
		match super::builtins_mod::try_repr_text(entry) {
			Ok(text) => out.push_str(&text),
			Err(()) => return ptr::null_mut(),
		}
	}
	out.push_str("])");
	if let Some(maxlen) = deque.maxlen {
		out.truncate(out.len() - 1);
		out.push_str(&format!(", maxlen={maxlen})"));
	}
	alloc_str_object(&out)
}

unsafe extern "C" fn deque_bool(object: *mut PyObject) -> c_int {
	match unsafe { as_deque(object) } {
		Some(deque) => c_int::from(!deque.lock().entries.is_empty()),
		None => -1,
	}
}

unsafe extern "C" fn deque_len_slot(object: *mut PyObject) -> isize {
	match unsafe { as_deque(object) } {
		Some(deque) => deque.lock().entries.len() as isize,
		None => -1,
	}
}

unsafe extern "C" fn deque_item_slot(object: *mut PyObject, index: isize) -> *mut PyObject {
	let Some(deque) = (unsafe { as_deque(object) }) else {
		return fail("deque receiver is invalid");
	};
	let entry = {
		let state = deque.lock();
		let len = state.entries.len() as isize;
		let index = if index < 0 { index + len } else { index };
		usize::try_from(index)
			.ok()
			.and_then(|index| state.entries.get(index).copied())
	};
	entry.unwrap_or_else(|| raise_index_error("deque index out of range"))
}

unsafe extern "C" fn deque_iter(object: *mut PyObject) -> *mut PyObject {
	if unsafe { as_deque(object) }.is_none() {
		return fail("deque receiver is invalid");
	}
	alloc_deque_iter(*DEQUE_ITER_TYPE as *mut PyType, untag(object).cast::<PyDeque>(), false)
}

unsafe extern "C" fn deque_reversed_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	if argc == 0 || argv.is_null() {
		return fail("deque.__reversed__ missing receiver");
	}
	let receiver = untag(unsafe { *argv });
	if unsafe { as_deque(receiver) }.is_none() {
		return fail("deque.__reversed__ receiver is invalid");
	}
	alloc_deque_iter(*DEQUE_REVERSE_ITER_TYPE as *mut PyType, receiver.cast::<PyDeque>(), true)
}

unsafe extern "C" fn identity_iter(object: *mut PyObject) -> *mut PyObject {
	object
}

/// `type(iter(d))(d, index=0)`, which skips the first `index` entries. Without
/// it, a call made an iterator without a deque, and advancing that crashed.
unsafe extern "C" fn deque_iter_new(
	cls: *mut PyType,
	args: *mut PyObject,
	_kwargs: *mut PyObject,
) -> *mut PyObject {
	let positional = match unsafe { crate::types::type_::positional_args_from_object(args) } {
		Ok(positional) => positional,
		Err(message) => return fail(message),
	};
	if positional.is_empty() || positional.len() > 2 {
		return raise_type_error("a deque iterator takes a deque and an optional index");
	}
	let object = untag(positional[0]);
	// SAFETY: Arguments are live objects.
	if unsafe { as_deque(object) }.is_none() {
		return raise_type_error("argument 1 must be collections.deque");
	}
	let skip = match positional.get(1) {
		None => 0,
		Some(&index) => match int_of(untag(index)) {
			Some(index) => usize::try_from(index).unwrap_or(0),
			None => return raise_type_error("an integer is required"),
		},
	};
	let reverse = ptr::eq(cls, *DEQUE_REVERSE_ITER_TYPE as *mut PyType);
	let object = alloc_deque_iter(cls, object.cast::<PyDeque>(), reverse);
	if !object.is_null() {
		// SAFETY: The call above returned a new iterator, which only this thread
		// can reach.
		let remaining = unsafe { &mut (*object.cast::<PyDequeIter>()).remaining };
		*remaining.get_mut() = remaining.get_mut().saturating_sub(skip);
	}
	object
}

unsafe extern "C" fn deque_iter_next(object: *mut PyObject) -> *mut PyObject {
	let object = untag(object);
	if object.is_null() {
		return fail("deque iterator receiver is NULL");
	}
	// SAFETY: Receiver is a live PyDequeIter allocated by `deque_iter`.
	let iter = unsafe { &*object.cast::<PyDequeIter>() };
	// SAFETY: `trace_deque_iter` keeps the deque alive.
	let deque = unsafe { &*iter.deque };
	let state = deque.lock();
	let remaining = iter.remaining.load(Ordering::Relaxed);
	// Like CPython, only a forward iterator reports a change after its end.
	let entry = if state.version != iter.version && !(iter.reverse && remaining == 0) {
		iter.remaining.store(0, Ordering::Relaxed);
		Err(())
	} else if remaining == 0 {
		Ok(None)
	} else {
		iter.remaining.store(remaining - 1, Ordering::Relaxed);
		let index = if iter.reverse {
			remaining - 1
		} else {
			state.entries.len() - remaining
		};
		Ok(state.entries.get(index).copied())
	};
	drop(state);
	match entry {
		Ok(Some(entry)) => entry,
		// Typed StopIteration: consumers (`for`, `list`, the `in` fallback in
		// `pon_contains`) distinguish exhaustion from failure by the pending
		// exception's type.
		Ok(None) => unsafe { abi::exc::pon_raise_stop_iteration(ptr::null_mut()) },
		Err(()) => raise_mutated(),
	}
}

// ---------------------------------------------------------------------------
// deque methods

/// Shared receiver/argument prologue for single-value deque methods.
unsafe fn deque_receiver_and_args<'a>(
	argv: *mut *mut PyObject,
	argc: usize,
	method: &str,
) -> Result<(&'a PyDeque, &'a [*mut PyObject]), *mut PyObject> {
	let Some(args) = (unsafe { arg_slice(argv, argc) }) else {
		return Err(fail(format!("deque.{method} received a NULL argv pointer")));
	};
	let Some((&receiver, rest)) = args.split_first() else {
		return Err(fail(format!("deque.{method} requires a receiver")));
	};
	let Some(deque) = (unsafe { as_deque(receiver) }) else {
		return Err(fail(format!("deque.{method} receiver is invalid")));
	};
	Ok((deque, rest))
}

unsafe extern "C" fn deque_append_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "append") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let &[value] = args else {
		return raise_type_error("append() takes exactly one argument");
	};
	deque.push(untag(value), false);
	none()
}

unsafe extern "C" fn deque_appendleft_method(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "appendleft") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let &[value] = args else {
		return raise_type_error("appendleft() takes exactly one argument");
	};
	deque.push(untag(value), true);
	none()
}

unsafe extern "C" fn deque_extend_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "extend") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let &[iterable] = args else {
		return raise_type_error("extend() takes exactly one argument");
	};
	match extend_deque(deque, untag(iterable), false) {
		Ok(()) => none(),
		Err(()) => ptr::null_mut(),
	}
}

unsafe extern "C" fn deque_extendleft_method(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "extendleft") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let &[iterable] = args else {
		return raise_type_error("extendleft() takes exactly one argument");
	};
	match extend_deque(deque, untag(iterable), true) {
		Ok(()) => none(),
		Err(()) => ptr::null_mut(),
	}
}

unsafe extern "C" fn deque_pop_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "pop") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	if !args.is_empty() {
		return raise_type_error("pop() takes no arguments");
	}
	let popped = {
		let mut state = deque.lock();
		let popped = state.entries.pop_back();
		if popped.is_some() {
			state.changed();
		}
		popped
	};
	popped.unwrap_or_else(|| raise_index_error("pop from an empty deque"))
}

unsafe extern "C" fn deque_popleft_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "popleft") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	if !args.is_empty() {
		return raise_type_error("popleft() takes no arguments");
	}
	let popped = {
		let mut state = deque.lock();
		let popped = state.entries.pop_front();
		if popped.is_some() {
			state.changed();
		}
		popped
	};
	popped.unwrap_or_else(|| raise_index_error("pop from an empty deque"))
}

unsafe extern "C" fn deque_clear_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "clear") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	if !args.is_empty() {
		return raise_type_error("clear() takes no arguments");
	}
	{
		let mut state = deque.lock();
		if !state.entries.is_empty() {
			state.entries.clear();
			state.changed();
		}
	}
	none()
}

unsafe extern "C" fn deque_copy_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "copy") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	if !args.is_empty() {
		return raise_type_error("copy() takes no arguments");
	}
	copy_deque(deque)
}

unsafe extern "C" fn deque_count_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "count") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let &[needle] = args else {
		return raise_type_error("count() takes exactly one argument");
	};
	let needle = untag(needle);
	let mut count = 0i64;
	let snapshot = Snapshot::new(deque);
	for &entry in snapshot.entries.iter() {
		match value_equal(entry, needle) {
			Ok(equal) => count += i64::from(equal),
			Err(()) => return ptr::null_mut(),
		}
		if snapshot.changed_here() {
			return raise_mutated();
		}
	}
	// SAFETY: Runtime allocation helper.
	unsafe { abi::pon_const_int(count) }
}

unsafe extern "C" fn deque_remove_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "remove") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let &[needle] = args else {
		return raise_type_error("remove() takes exactly one argument");
	};
	let needle = untag(needle);
	'search: loop {
		let snapshot = Snapshot::new(deque);
		for (index, &entry) in snapshot.entries.iter().enumerate() {
			let equal = match value_equal(entry, needle) {
				Ok(equal) => equal,
				Err(()) => return ptr::null_mut(),
			};
			if snapshot.changed_here() {
				return raise_index_error("deque mutated during iteration");
			}
			if !equal {
				continue;
			}
			let mut state = deque.lock();
			let position = if state.version == snapshot.version {
				Some(index)
			} else {
				// Another thread moved or removed the entry.
				state.entries.iter().position(|&other| other == entry)
			};
			let Some(position) = position else {
				continue 'search;
			};
			state.entries.remove(position);
			state.changed();
			drop(state);
			return none();
		}
		break;
	}
	abi::exc::raise_kind_error_text(ExceptionKind::ValueError, "deque.remove(x): x not in deque")
}

unsafe extern "C" fn deque_rotate_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "rotate") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	if args.len() > 1 {
		return raise_type_error("rotate() takes at most one argument");
	}
	let steps = match args.first().copied().map(untag) {
		None => 1,
		Some(value) => match int_of(value) {
			Some(steps) => steps,
			None => return raise_type_error("an integer is required"),
		},
	};
	{
		let mut state = deque.lock();
		let len = state.entries.len();
		if len > 1 {
			state
				.entries
				.rotate_right(steps.rem_euclid(len as i64) as usize);
			state.changed();
		}
	}
	none()
}

/// `==` through the runtime rich comparison; identity short-circuits first.
fn value_equal(lhs: *mut PyObject, rhs: *mut PyObject) -> Result<bool, ()> {
	if lhs == rhs {
		return Ok(true);
	}
	// SAFETY: Comparison helper follows the NULL-sentinel error contract.
	let result = unsafe { crate::abstract_op::rich_compare(crate::abstract_op::RICH_EQ, lhs, rhs) };
	if result.is_null() {
		return Err(());
	}
	// SAFETY: Truthiness helper follows the error-sentinel contract.
	match unsafe { abi::pon_is_true(result) } {
		0 => Ok(false),
		1 => Ok(true),
		_ => Err(()),
	}
}

/// `tp_richcmp` for deque: element-wise `==`/`!=` against another deque;
/// everything else (ordering, foreign operands) is NotImplemented so the
/// dispatcher applies identity/reflected fallbacks like CPython.
unsafe extern "C" fn deque_richcmp_slot(
	left: *mut PyObject,
	right: *mut PyObject,
	op: c_int,
) -> *mut PyObject {
	let want_equal = match u8::try_from(op) {
		Ok(RICH_EQ) => true,
		Ok(RICH_NE) => false,
		// SAFETY: Singleton accessor.
		_ => return unsafe { abi::pon_not_implemented() },
	};
	let (lhs, rhs) = (untag(left), untag(right));
	let (Some(lhs), Some(rhs)) = (unsafe { (as_deque(lhs), as_deque(rhs)) }) else {
		// SAFETY: Singleton accessor.
		return unsafe { abi::pon_not_implemented() };
	};
	let equal = if ptr::eq(lhs, rhs) {
		true
	} else {
		let (a, b) = (Snapshot::new(lhs), Snapshot::new(rhs));
		let mut equal = a.entries.len() == b.entries.len();
		for (&x, &y) in a.entries.iter().zip(b.entries.iter()) {
			if !equal {
				break;
			}
			if a.changed_here() || b.changed_here() {
				return raise_mutated();
			}
			equal = match value_equal(x, y) {
				Ok(equal) => equal,
				Err(()) => return ptr::null_mut(),
			};
		}
		if equal && (a.changed_here() || b.changed_here()) {
			return raise_mutated();
		}
		equal
	};
	// SAFETY: Boolean constant allocator.
	unsafe { abi::pon_const_bool(c_int::from(equal == want_equal)) }
}

/// `sq_contains` for deque: linear equality scan (`pon_contains` protocol:
/// 1 found, 0 absent, -1 error with the exception pending).
unsafe extern "C" fn deque_contains_slot(object: *mut PyObject, item: *mut PyObject) -> c_int {
	let Some(deque) = (unsafe { as_deque(object) }) else {
		let _ = fail("deque contains receiver is invalid");
		return -1;
	};
	let needle = untag(item);
	let snapshot = Snapshot::new(deque);
	for &entry in snapshot.entries.iter() {
		match value_equal(entry, needle) {
			Ok(true) => return 1,
			Ok(false) => {},
			Err(()) => return -1,
		}
		if snapshot.changed_here() {
			raise_mutated();
			return -1;
		}
	}
	0
}

/// `deque.index(x[, start[, stop]])` with CPython's negative-index wrap and
/// clamping; a miss raises CPython 3.14's fixed-text ValueError.
unsafe extern "C" fn deque_index_method(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let (deque, args) = match unsafe { deque_receiver_and_args(argv, argc, "index") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	if args.is_empty() || args.len() > 3 {
		return raise_type_error("index() takes 1 to 3 arguments");
	}
	let needle = untag(args[0]);
	let snapshot = Snapshot::new(deque);
	let len = snapshot.entries.len() as i64;
	let mut bounds = [0i64, len];
	for (slot, &value) in bounds.iter_mut().zip(&args[1..]) {
		let Some(mut index) = int_of(untag(value)) else {
			return raise_type_error("an integer is required");
		};
		if index < 0 {
			index += len;
		}
		*slot = index.clamp(0, len);
	}
	let [start, stop] = bounds;
	for index in start..stop {
		match value_equal(snapshot.entries[index as usize], needle) {
			// SAFETY: Runtime allocation helper.
			Ok(true) => return unsafe { abi::pon_const_int(index) },
			Ok(false) => {},
			Err(()) => return ptr::null_mut(),
		}
		if snapshot.changed_here() {
			return raise_mutated();
		}
	}
	abi::exc::raise_kind_error_text(ExceptionKind::ValueError, "deque.index(x): x not in deque")
}

// ---------------------------------------------------------------------------
// defaultdict
//
// A real dict-layout heap class assembled through the same machinery as a
// Python-level `class defaultdict(dict)`: instances are
// `PyDictSubclassInstance` (full native dict protocol, GC-heap allocated and
// traced), `default_factory` lives in the instance attribute dict (readable
// and writable like CPython's member), and misses reach
// `defaultdict.__missing__` through the hook in `pon_dict_get_item`.

const DEFAULT_FACTORY: &str = "default_factory";

/// Reads `default_factory` straight from the instance attribute dict
/// (CPython reads the C member).  NULL means "unset", which callers treat
/// exactly like `None`.
unsafe fn defaultdict_factory(receiver: *mut PyObject) -> *mut PyObject {
	let instance = receiver.cast::<crate::types::type_::PyHeapInstance>();
	// SAFETY: The caller proved the dict-subclass layout, whose prefix is
	// `PyHeapInstance`.
	let dict = unsafe { (*instance).dict };
	if dict.is_null() {
		return ptr::null_mut();
	}
	// SAFETY: Instance attribute dicts are live `PyClassDict` boxes.
	unsafe { (&*dict).get(intern(DEFAULT_FACTORY)) }.unwrap_or(ptr::null_mut())
}

/// Receiver prologue shared by the defaultdict methods.
unsafe fn defaultdict_receiver_and_args<'a>(
	argv: *mut *mut PyObject,
	argc: usize,
	method: &str,
) -> Result<(*mut PyObject, &'a [*mut PyObject]), *mut PyObject> {
	let Some(args) = (unsafe { arg_slice(argv, argc) }) else {
		return Err(fail(format!("defaultdict.{method} received a NULL argv pointer")));
	};
	let Some((&receiver, rest)) = args.split_first() else {
		return Err(fail(format!("defaultdict.{method} requires a receiver")));
	};
	let receiver = untag(receiver);
	if receiver.is_null() || unsafe { !crate::types::dict::is_dict_subclass_instance(receiver) } {
		return Err(raise_type_error(&format!(
			"descriptor '{method}' requires a 'collections.defaultdict' object"
		)));
	}
	Ok((receiver, rest))
}

/// `defaultdict.__init__(self, default_factory=None,
/// mapping_or_iterable=None)`.
unsafe extern "C" fn defaultdict_init_method(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let (receiver, args) = match unsafe { defaultdict_receiver_and_args(argv, argc, "__init__") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	if args.len() > 2 {
		return raise_type_error("defaultdict expected at most 2 arguments");
	}
	let factory = match args.first().copied().map(untag) {
		None => none(),
		Some(value) if value == none() => none(),
		Some(value) => {
			if !crate::abi::call::is_callable_object(value) {
				return raise_type_error("first argument must be callable or None");
			}
			value
		},
	};
	let instance = receiver.cast::<crate::types::type_::PyHeapInstance>();
	// SAFETY: `defaultdict_receiver_and_args` proved the heap-instance prefix.
	let mut dict = unsafe { (*instance).dict };
	if dict.is_null() {
		dict = crate::types::type_::new_namespace();
		// SAFETY: Prefix write on the proved layout.
		unsafe { (*instance).dict = dict };
	}
	// SAFETY: Instance attribute dicts are live `PyClassDict` boxes.
	unsafe { (&mut *dict).set(intern(DEFAULT_FACTORY), factory) };
	if let Some(&source) = args.get(1) {
		let source = untag(source);
		let mut pairs = Rooted::new();
		// SAFETY: Update-pair collection follows the error-sentinel contract.
		if unsafe { super::builtins_mod::collect_dict_update_pairs(source, &mut pairs) }.is_err() {
			return ptr::null_mut();
		}
		for pair in pairs.chunks_exact(2) {
			// SAFETY: Receiver embeds dict storage; helper self-normalizes.
			if unsafe { crate::abi::map::pon_dict_set_item_status(receiver, pair[0], pair[1]) } < 0 {
				return ptr::null_mut();
			}
		}
	}
	none()
}

/// `defaultdict.__missing__(self, key)`: no factory raises `KeyError(key)`;
/// otherwise the factory result is INSERTED under `key`, then returned.
unsafe extern "C" fn defaultdict_missing_method(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let (receiver, args) = match unsafe { defaultdict_receiver_and_args(argv, argc, "__missing__") }
	{
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let &[key] = args else {
		return raise_type_error("__missing__() takes exactly one argument");
	};
	let factory = unsafe { defaultdict_factory(receiver) };
	if factory.is_null() || factory == none() {
		// SAFETY: Raise helper self-normalizes the key.
		return unsafe { abi::exc::pon_raise_key_error(key) };
	}
	// SAFETY: Call helper follows the NULL-sentinel error contract.
	let value = unsafe { abi::pon_call(factory, ptr::null_mut(), 0) };
	if value.is_null() {
		return ptr::null_mut();
	}
	// SAFETY: Receiver embeds dict storage; helper self-normalizes.
	if unsafe { crate::abi::map::pon_dict_set_item_status(receiver, key, value) } < 0 {
		return ptr::null_mut();
	}
	value
}

/// `repr(defaultdict)` -> `defaultdict(<factory>, {...})`.
unsafe extern "C" fn defaultdict_repr_method(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let (receiver, _) = match unsafe { defaultdict_receiver_and_args(argv, argc, "__repr__") } {
		Ok(pair) => pair,
		Err(raised) => return raised,
	};
	let factory = unsafe { defaultdict_factory(receiver) };
	let factory_repr = if factory.is_null() {
		"None".to_owned()
	} else if let Some(_guard) = super::builtins_mod::ReprGuard::enter(factory) {
		match super::builtins_mod::try_repr_text(factory) {
			Ok(text) => text,
			Err(()) => return ptr::null_mut(),
		}
	} else {
		"...".to_owned()
	};
	// No-dispatch repr renders the embedded dict storage as `{...}` without
	// re-entering this `__repr__`.
	let storage_repr = match super::builtins_mod::repr_text_no_dispatch(receiver) {
		Ok(text) => text,
		Err(()) => return ptr::null_mut(),
	};
	alloc_str_object(&format!("defaultdict({factory_repr}, {storage_repr})"))
}

/// Builds (once) the `collections.defaultdict` heap class: base `dict`, a
/// namespace of native methods, C3 MRO, and GC rooting all through
/// `build_class_from_namespace` — exactly what a Python-level
/// `class defaultdict(dict)` would get.
fn defaultdict_type() -> Result<*mut PyObject, String> {
	static TYPE: Mutex<usize> = Mutex::new(0);
	let mut slot = TYPE.lock().unwrap_or_else(|poison| poison.into_inner());
	if *slot != 0 {
		return Ok(*slot as *mut PyObject);
	}
	let type_type = abi::runtime_type_type();
	if type_type.is_null() {
		return Err("runtime type type is not initialized".to_owned());
	}
	let dict_type = crate::types::dict::dict_type(type_type);
	let namespace = crate::types::type_::new_namespace();
	let natives: &[(&str, BuiltinFn)] = &[
		("__init__", defaultdict_init_method),
		("__missing__", defaultdict_missing_method),
		("__repr__", defaultdict_repr_method),
	];
	for &(method, entry) in natives {
		let interned = intern(method);
		// SAFETY: `entry` is a live builtin entry point with the runtime
		// calling convention.
		let function =
			unsafe { abi::pon_make_function(entry as *const u8, VARIADIC_ARITY, interned) };
		if function.is_null() {
			return Err(format!("failed to allocate defaultdict.{method}"));
		}
		// SAFETY: Freshly built namespace box.
		unsafe { (&mut *namespace).set(interned, function) };
	}
	// SAFETY: The dict type is a live type object; the namespace was built above.
	let class = unsafe {
		crate::types::type_::build_class_from_namespace(
			"collections.defaultdict",
			&[dict_type.cast::<PyObject>()],
			namespace,
			&[],
		)
	};
	if class.is_null() {
		pon_err_clear();
		return Err("failed to construct collections.defaultdict".to_owned());
	}
	*slot = class as usize;
	Ok(class)
}

// ---------------------------------------------------------------------------

pub(super) fn make_module() -> Result<*mut PyObject, String> {
	let name = "_collections";
	// SAFETY: Runtime allocation helper; NULL is checked below.
	let name_obj = unsafe { abi::pon_const_str(name.as_ptr(), name.len()) };
	if name_obj.is_null() {
		return Err("failed to allocate _collections.__name__".to_owned());
	}
	let defaultdict = defaultdict_type()?;
	let module = install_module(name, vec![
		(intern("__name__"), name_obj),
		(intern("defaultdict"), defaultdict),
		(intern("deque"), deque_type().cast::<PyObject>()),
		(intern("_deque_iterator"), (*DEQUE_ITER_TYPE as *mut PyType).cast::<PyObject>()),
		(
			intern("_deque_reverse_iterator"),
			(*DEQUE_REVERSE_ITER_TYPE as *mut PyType).cast::<PyObject>(),
		),
	])?;
	Ok(module)
}
