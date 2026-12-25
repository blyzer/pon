//! GC roots for native objects that hold GC-heap references.
//!
//! Native seeds used to allocate their objects as `Box::into_raw` leaked
//! boxes, which `pon-gc` marking can neither reach nor trace.  Any GC-heap
//! reference such an object holds (a source iterator, a saved value, a
//! callable) was invisible to `crate::abi::collect` and would be swept while
//! the holder is still live — a use-after-free the first time the iterator
//! advances again.
//!
//! [`alloc_traced`] is the preferred fix: it allocates the object on the GC
//! heap and traces what its [`HeldRoots`] impl reports.  Such an object is kept
//! alive by whatever references it and reclaimed once unreferenced, so nothing
//! about it is pinned for the life of the process.
//!
//! [`RootRegistry`] is the older mechanism, kept for objects that must stay
//! immortal and for the startup fallback: every allocation registers itself
//! together with a monomorphized [`HeldRoots`] thunk, and each collection
//! replays the thunks to enumerate the currently held references.  Registries
//! only grow and entries are never invalidated; the held sources stay pinned
//! for the process lifetime, and every collection replays every entry ever
//! registered.  Set `PON_GC_STATS=1` or `2` to see per-registry entry counts
//! and the GC-heap objects each family pins (`crate::gcstats`).
//!
//! `held_roots` runs while `crate::abi::collect` holds the runtime lock, so
//! thunks must not re-enter the runtime: they only read fields of their own
//! (live, leaked) allocation and report pointers.  NULL fields and tagged
//! immediates are filtered here; pointers to other leaked boxes are harmless
//! to report (the collector ignores addresses outside its heap).

use std::{
	any::TypeId as RustTypeId,
	mem, ptr,
	sync::{
		Mutex,
		atomic::{AtomicBool, AtomicU32, Ordering},
	},
};

use pon_gc::{GcTypeInfo, TypeId};

use crate::object::PyObject;

/// Enumerates every possibly-GC-heap reference one leaked-box object holds.
///
/// Implementations report raw field values as-is: NULL slots and tagged
/// immediates are fine (the registry filters them), and exhausted iterators
/// that null their sources naturally stop reporting them.
pub(crate) trait HeldRoots {
	/// Calls `push` for each held reference.
	///
	/// # Safety
	/// `self` must be a live allocation of the implementing layout; the
	/// implementation must not re-enter the runtime.
	unsafe fn held_roots(&self, push: &mut dyn FnMut(*mut PyObject));
}

/// Type-erased [`HeldRoots::held_roots`] entry for one registered object.
type RootsFn = unsafe fn(*mut PyObject, &mut dyn FnMut(*mut PyObject));

unsafe fn roots_thunk<T: HeldRoots>(object: *mut PyObject, push: &mut dyn FnMut(*mut PyObject)) {
	// SAFETY: The registry only pairs `roots_thunk::<T>` with objects that
	// were allocated as `T`, and registered objects are immortal.
	unsafe { (*object.cast::<T>()).held_roots(push) }
}

/// First GC type id handed out to layouts allocated through [`alloc_traced`].
/// Fixed ids are all below this, and span metadata stores ids in 16 bits.
const FIRST_DYNAMIC_TYPE_ID: u32 = 1000;

static NEXT_DYNAMIC_TYPE_ID: AtomicU32 = AtomicU32::new(FIRST_DYNAMIC_TYPE_ID);

/// `(Rust layout, GC type id, layout name)` for every layout allocated through
/// [`alloc_traced`], so `PON_GC_STATS` can print a name for the id.
static DYNAMIC_TYPES: Mutex<Vec<(RustTypeId, u32, &'static str)>> = Mutex::new(Vec::new());

fn dynamic_type_id<T: 'static>() -> u32 {
	let layout = RustTypeId::of::<T>();
	let mut types = DYNAMIC_TYPES
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	if let Some(&(_, id, _)) = types.iter().find(|(known, ..)| *known == layout) {
		return id;
	}
	let id = NEXT_DYNAMIC_TYPE_ID.fetch_add(1, Ordering::Relaxed);
	types.push((layout, id, core::any::type_name::<T>()));
	id
}

/// Name of the layout behind a dynamic GC type id, for diagnostics.
pub(crate) fn dynamic_type_name(id: u32) -> Option<&'static str> {
	DYNAMIC_TYPES
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.iter()
		.find(|(_, known, _)| *known == id)
		.map(|(_, _, name)| *name)
}

/// Reports the references a [`HeldRoots`] layout holds as GC children.
unsafe extern "C" fn trace_held<T: HeldRoots>(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	// A finalized block can still be reached through a stale conservative
	// pointer until a later cycle frees it; its fields are already dropped, so
	// there is nothing left to trace (see `finalize_held`).
	// SAFETY: Every block of this id begins with an object header.
	if unsafe { (*object.cast::<PyObject>()).ob_type }.is_null() {
		return;
	}
	// SAFETY: Only called for live blocks of this layout's dynamic type id,
	// which `alloc_traced` initialized as a `T`.
	let value = unsafe { &*object.cast::<T>() };
	let mut push = |field: *mut PyObject| {
		if !field.is_null() && crate::tag::is_heap(field) {
			visitor(field.cast::<u8>());
		}
	};
	// SAFETY: `object` is a live `T`; the visitor only records the pointer.
	unsafe { value.held_roots(&mut push) };
}

/// Drops the Rust-owned fields of a `T` the collector is freeing.
///
/// The block outlives its finalizer by at least one cycle, and a stale
/// conservative pointer can make that cycle trace it again, so the object
/// header's type is cleared afterwards: [`trace_held`] treats a block without
/// a type as already torn down.
unsafe extern "C" fn finalize_held<T>(object: *mut u8) {
	if !object.is_null() {
		// SAFETY: Called once for a dead block holding an initialized `T`.
		unsafe {
			ptr::drop_in_place(object.cast::<T>());
			(*object.cast::<PyObject>()).ob_type = ptr::null();
		}
	}
}

/// Startup fallback for [`alloc_traced`]: objects created before the GC heap is
/// published stay leaked and are rooted through this registry. Empty in a
/// running program.
static STARTUP_REGISTRY: RootRegistry = RootRegistry::named("startup");

/// Allocates `value` on the GC heap and traces what it holds.
///
/// A leaked box that holds GC references is invisible to marking, so the old
/// pattern registered each one in a [`RootRegistry`] and pinned everything it
/// referenced for the life of the process: the box, its registry entry and its
/// sources were never freed. As a heap object the value is kept alive by
/// whatever references it, its fields are traced like any other object's, and
/// an unreferenced one is reclaimed (dropping any Rust-owned fields).
///
/// `T` must start with a [`PyObject`]-compatible header, like every native
/// layout. Falls back to a rooted leaked box only before the heap is
/// published.
pub(crate) fn alloc_traced<T: HeldRoots + 'static>(value: T) -> *mut PyObject {
	let info = GcTypeInfo {
		size:     mem::size_of::<T>(),
		trace:    trace_held::<T>,
		finalize: mem::needs_drop::<T>()
			.then_some(finalize_held::<T> as unsafe extern "C" fn(*mut u8)),
	};
	match crate::abi::try_alloc_gc_object(TypeId(dynamic_type_id::<T>()), info) {
		Some(block) => {
			let block = block.cast::<T>();
			// SAFETY: `try_alloc_gc_object` returned a zeroed block of `size_of::<T>()`.
			unsafe { ptr::write(block, value) };
			block.cast::<PyObject>()
		},
		None => STARTUP_REGISTRY.register::<T>(Box::into_raw(Box::new(value)).cast::<PyObject>()),
	}
}

/// Heap objects cached in Rust statics, which marking cannot see.
static PINNED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Keeps `object` alive for the life of the process and returns it.
///
/// Every heap object stored in a Rust static (a lazily created function, a
/// singleton list) needs this: nothing else references it, so without the pin
/// it is reclaimed a few collections later and the static dangles. NULL is
/// passed through.
pub(crate) fn pin_static(object: *mut PyObject) -> *mut PyObject {
	if !object.is_null() {
		PINNED
			.lock()
			.unwrap_or_else(|poison| poison.into_inner())
			.push(object as usize);
	}
	object
}

/// References held by startup-fallback objects and pinned statics. Consumed by
/// `crate::abi::collect`.
pub(crate) fn gc_held_roots() -> Vec<*mut PyObject> {
	let mut roots = STARTUP_REGISTRY.held_roots();
	let pinned = PINNED.lock().unwrap_or_else(|poison| poison.into_inner());
	roots.extend(pinned.iter().map(|&address| address as *mut PyObject));
	roots
}

/// Every named registry that has received an entry, so
/// [`snapshot_named_registries`] can report on all families without each
/// module exposing its own hook.  `register` takes `&'static self`, so a
/// registry can only be listed if it lives for the whole process.
static NAMED_REGISTRIES: Mutex<Vec<&'static RootRegistry>> = Mutex::new(Vec::new());

/// Append-only registry of one native family's leaked-box allocations.
pub(crate) struct RootRegistry {
	name:    Option<&'static str>,
	listed:  AtomicBool,
	entries: Mutex<Vec<(usize, RootsFn)>>,
}

impl RootRegistry {
	/// An anonymous registry, invisible to [`snapshot_named_registries`].
	/// Production registries are all [`RootRegistry::named`].
	#[cfg(test)]
	pub(crate) const fn new() -> Self {
		Self { name: None, listed: AtomicBool::new(false), entries: Mutex::new(Vec::new()) }
	}

	/// A registry that reports under `name` in `PON_GC_STATS` diagnostics.
	///
	/// Initialize a `static` item with it: [`RootRegistry::register`] needs a
	/// `&'static` registry, and the diagnostics keep that reference for the life
	/// of the process.
	pub(crate) const fn named(name: &'static str) -> Self {
		Self { name: Some(name), listed: AtomicBool::new(false), entries: Mutex::new(Vec::new()) }
	}

	/// Records a freshly leaked `T` allocation and echoes the pointer, so
	/// allocation sites can wrap their `Box::into_raw(..).cast()` expression.
	pub(crate) fn register<T: HeldRoots>(&'static self, object: *mut PyObject) -> *mut PyObject {
		self
			.entries
			.lock()
			.unwrap_or_else(|poison| poison.into_inner())
			.push((object as usize, roots_thunk::<T>));
		if self.name.is_some() && !self.listed.swap(true, Ordering::AcqRel) {
			NAMED_REGISTRIES
				.lock()
				.unwrap_or_else(|poison| poison.into_inner())
				.push(self);
		}
		object
	}

	/// Number of leaked allocations ever registered. Entries are never
	/// removed, so this only grows.
	pub(crate) fn len(&self) -> usize {
		self
			.entries
			.lock()
			.unwrap_or_else(|poison| poison.into_inner())
			.len()
	}

	/// Every reference currently held across the family, NULL-free and with
	/// tagged immediates dropped.  Consumed by `crate::abi::collect`.
	pub(crate) fn held_roots(&self) -> Vec<*mut PyObject> {
		let entries = self
			.entries
			.lock()
			.unwrap_or_else(|poison| poison.into_inner());
		let mut roots = Vec::new();
		let mut push = |value: *mut PyObject| {
			if !value.is_null() && crate::tag::is_heap(value) {
				roots.push(value);
			}
		};
		for &(addr, thunk) in entries.iter() {
			// SAFETY: Entries pair live immortal allocations with the thunk
			// monomorphized for their layout (`register` is the only writer).
			unsafe { thunk(addr as *mut PyObject, &mut push) };
		}
		roots
	}
}

/// What one named registry holds right now, for `PON_GC_STATS` diagnostics.
pub(crate) struct RegistrySnapshot {
	pub(crate) name:    &'static str,
	/// Leaked allocations ever registered (never shrinks).
	pub(crate) entries: usize,
	/// Distinct GC-heap objects those allocations currently reference.
	pub(crate) held:    Vec<*mut PyObject>,
}

/// Snapshots every named registry that has received an entry.
///
/// Replays each registry's thunks exactly as a collection does, so call it
/// under the same conditions: with the runtime lock held, from a thread that
/// is allowed to read the holders' fields.
pub(crate) fn snapshot_named_registries() -> Vec<RegistrySnapshot> {
	let registries = NAMED_REGISTRIES
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.clone();
	registries
		.into_iter()
		.filter_map(|registry| {
			let name = registry.name?;
			let mut held = registry.held_roots();
			held.sort_unstable();
			held.dedup();
			Some(RegistrySnapshot { name, entries: registry.len(), held })
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Leaks a header-only allocation to stand in for a GC-heap value.  Box
	/// alignment keeps the low tag bits clear, so `crate::tag::is_heap`
	/// accepts it under both feature configurations.  Test allocations are
	/// deliberately leaked, matching the immortal leaked-box model the
	/// registry serves.
	fn heap_value() -> *mut PyObject {
		Box::into_raw(Box::new(PyObject::new(core::ptr::null())))
	}

	/// `held_roots` promises a NULL-free set of held references, not an
	/// ordering; comparisons sort both sides.
	fn sorted(mut roots: Vec<*mut PyObject>) -> Vec<*mut PyObject> {
		roots.sort_unstable();
		roots
	}

	/// Iterator-like layout reporting both of its source slots.
	#[repr(C)]
	struct PairHolder {
		header: PyObject,
		first:  *mut PyObject,
		second: *mut PyObject,
	}

	impl HeldRoots for PairHolder {
		unsafe fn held_roots(&self, push: &mut dyn FnMut(*mut PyObject)) {
			push(self.first);
			push(self.second);
		}
	}

	fn leak_pair(first: *mut PyObject, second: *mut PyObject) -> *mut PyObject {
		let header = PyObject::new(core::ptr::null());
		Box::into_raw(Box::new(PairHolder { header, first, second })).cast()
	}

	/// A second layout whose one root sits at `PairHolder::second`'s offset,
	/// with a non-root pointer at `PairHolder::first`'s offset: a thunk
	/// dispatched with the wrong layout observably reports `decoy`.
	#[repr(C)]
	struct SkewHolder {
		header: PyObject,
		decoy:  *mut PyObject,
		held:   *mut PyObject,
	}

	impl HeldRoots for SkewHolder {
		unsafe fn held_roots(&self, push: &mut dyn FnMut(*mut PyObject)) {
			push(self.held);
		}
	}

	/// `register` needs a `&'static` registry; tests leak one per case.
	fn leak_registry() -> &'static RootRegistry {
		Box::leak(Box::new(RootRegistry::new()))
	}

	fn leak_skew(decoy: *mut PyObject, held: *mut PyObject) -> *mut PyObject {
		let header = PyObject::new(core::ptr::null());
		Box::into_raw(Box::new(SkewHolder { header, decoy, held })).cast()
	}

	#[test]
	fn register_echoes_the_pointer_it_was_given() {
		let registry = leak_registry();
		assert!(registry.held_roots().is_empty());

		let object = leak_pair(heap_value(), heap_value());
		assert_eq!(registry.register::<PairHolder>(object), object);
	}

	#[test]
	fn held_roots_dispatches_each_entry_through_its_own_layout() {
		let registry = leak_registry();
		let (a, b, c) = (heap_value(), heap_value(), heap_value());
		let decoy = heap_value();

		registry.register::<PairHolder>(leak_pair(a, b));
		registry.register::<SkewHolder>(leak_skew(decoy, c));

		// Exactly the union of what each impl pushes: a swapped or
		// wrong-layout thunk would surface `decoy` (SkewHolder read through
		// PairHolder's layout) or drop a root.
		assert_eq!(sorted(registry.held_roots()), sorted(vec![a, b, c]));
	}

	#[test]
	fn held_roots_drops_null_fields_on_every_replay() {
		let registry = leak_registry();
		let kept = heap_value();
		let released = heap_value();
		let holder = leak_pair(kept, released);
		registry.register::<PairHolder>(holder);

		assert_eq!(sorted(registry.held_roots()), sorted(vec![kept, released]));

		// An exhausted iterator nulls its source; the next replay must stop
		// reporting it without any registry update.
		unsafe { (*holder.cast::<PairHolder>()).second = core::ptr::null_mut() };
		assert_eq!(registry.held_roots(), vec![kept]);
	}

	#[test]
	fn held_roots_drops_tagged_immediates() {
		let registry = leak_registry();
		let boxed = heap_value();
		registry.register::<PairHolder>(leak_pair(crate::tag::tag_small_int(7), boxed));
		assert_eq!(registry.held_roots(), vec![boxed]);
	}

	static NAMED_FOR_TEST: RootRegistry = RootRegistry::named("test-family");

	#[test]
	fn named_registries_report_entries_and_distinct_held_roots() {
		let shared = heap_value();
		let other = heap_value();
		NAMED_FOR_TEST.register::<PairHolder>(leak_pair(shared, other));
		NAMED_FOR_TEST.register::<PairHolder>(leak_pair(shared, core::ptr::null_mut()));

		let snapshot = snapshot_named_registries()
			.into_iter()
			.find(|snapshot| snapshot.name == "test-family")
			.expect("a named registry with entries is listed");
		assert_eq!(snapshot.entries, 2);
		// `shared` is held twice but counted once.
		assert_eq!(sorted(snapshot.held), sorted(vec![shared, other]));
	}

	#[test]
	fn anonymous_registries_are_never_listed() {
		let registry = leak_registry();
		registry.register::<PairHolder>(leak_pair(heap_value(), heap_value()));
		// Anonymous registries must stay out of the diagnostics list even after
		// use. Other tests register named families concurrently, so check this
		// registry's identity rather than the list length.
		let listed = NAMED_REGISTRIES
			.lock()
			.unwrap_or_else(|poison| poison.into_inner())
			.iter()
			.any(|named| std::ptr::eq(*named, registry));
		assert!(!listed, "an anonymous registry was listed for PON_GC_STATS");
	}
}
