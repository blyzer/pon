//! Set implementation.

use core::{
	ffi::c_int,
	mem::{offset_of, size_of},
	ptr,
};
use std::sync::LazyLock;

use crate::{
	object::{PyNumberMethods, PyObject, PyObjectHeader, PySequenceMethods, PyType},
	rooted::Rooted,
	types::{
		dict::{
			dict_entries_snapshot, dispatch_user_eq, hash_object, object_equal,
			object_equal_structural, type_name,
		},
		type_,
	},
};

/// Boxed mutable Python `set`.
#[repr(C)]
#[derive(Debug)]
pub struct PySet {
	/// Common object header; this field must remain first.
	pub ob_base: PyObjectHeader,
	/// Unique elements in insertion order.
	pub entries: Vec<*mut PyObject>,
	/// Open-addressed element index table. Buckets store indexes into `entries`.
	pub buckets: Vec<Option<usize>>,
	/// The hash of each entry, from when it was added.
	pub hashes:  Vec<isize>,
	/// Counts changes to the elements, so a lookup that ran Python code can tell
	/// whether its indexes are still valid.
	pub version: u64,
}

/// Iterator over a set or frozenset.
///
/// The elements of a set are in insertion order, so one that is removed and
/// added again moves to the end. The iterator therefore remembers the element
/// that comes next, and returns no more elements than there were at first.
#[repr(C)]
#[derive(Debug)]
pub struct PySetIter {
	/// Common object header; this field must remain first.
	pub ob_base: PyObjectHeader,
	/// Traversed set/frozenset object, or null once it is exhausted.
	pub set:     *mut PyObject,
	/// Index of the next element, as of `version`.
	pub index:   usize,
	/// The element returned last, or null before the first one.
	pub current: *mut PyObject,
	/// The next element, or null before the first one and at the end.
	pub next:    *mut PyObject,
	/// The set's version when `index` was stored.
	pub version: u64,
	/// The set's size at the start, or `usize::MAX` after it has changed.
	pub used:    usize,
	/// How many more elements to return.
	pub left:    usize,
}

impl PySetIter {
	/// The next element of the set, which has `entries` as of `version`, or
	/// null at the end.
	pub fn advance(&mut self, entries: &[*mut PyObject], version: u64) -> *mut PyObject {
		if self.version != version && !self.current.is_null() {
			// Removals move the elements after them to the left. If the next
			// element itself was removed, go on from the one before it, or
			// assume that both were.
			let position = |object, end: usize| {
				let end = entries.len().min(end);
				entries[..end].iter().rposition(|&entry| entry == object)
			};
			self.index = position(self.next, self.index.saturating_add(1))
				.or_else(|| Some(position(self.current, self.index)? + 1))
				.unwrap_or_else(|| self.index.saturating_sub(1));
		}
		self.version = version;
		let Some(&value) = entries.get(self.index).filter(|_| self.left != 0) else {
			self.set = ptr::null_mut();
			self.current = ptr::null_mut();
			self.next = ptr::null_mut();
			return ptr::null_mut();
		};
		self.current = value;
		self.index += 1;
		self.left -= 1;
		self.next = entries.get(self.index).copied().unwrap_or(ptr::null_mut());
		value
	}
}

/// Builds the runtime type object for mutable sets.
#[must_use]
pub fn set_type(type_type: *const PyType) -> *mut PyType {
	static TYPE: LazyLock<usize> = LazyLock::new(|| {
		let mut sequence = PySequenceMethods::EMPTY;
		sequence.sq_length = Some(set_len_slot);
		sequence.sq_contains = Some(set_contains_slot);

		let mut number = PyNumberMethods::EMPTY;
		number.nb_or = Some(set_union_slot);
		number.nb_and = Some(set_intersection_slot);
		number.nb_xor = Some(set_symmetric_difference_slot);
		number.nb_subtract = Some(set_difference_slot);
		number.nb_inplace_or = Some(set_inplace_union_slot);
		number.nb_inplace_and = Some(set_inplace_intersection_slot);
		number.nb_inplace_xor = Some(set_inplace_symmetric_difference_slot);
		number.nb_inplace_subtract = Some(set_inplace_difference_slot);
		let mut ty = PyType::new(ptr::null(), "set", size_of::<PySet>());
		// CPython MRO parity: `set` derives `object`, so instance and class
		// lookups inherit the object dunder surface (`__reduce_ex__` backs
		// copy/deepcopy/pickle; `set.__new__` resolves to `object.__new__`).
		ty.tp_base =
			crate::native::builtins_mod::builtin_native_type("object").unwrap_or(ptr::null_mut());
		ty.tp_as_sequence = Box::into_raw(Box::new(sequence));
		ty.tp_as_number = Box::into_raw(Box::new(number));
		ty.tp_iter = Some(set_iter_slot);
		ty.tp_richcmp = Some(set_richcmp_slot);
		ty.tp_getattro = Some(set_getattro_slot);
		let ty = Box::into_raw(Box::new(ty));
		// MRO lookups gate on the namespaced-type registry; register so
		// `lookup_in_type(set, ...)` walks to `object`'s dunder surface.
		crate::sync::register_namespaced_type(ty);
		ty as usize
	});
	let ty = *TYPE as *mut PyType;
	unsafe { install_type_type(ty, type_type) };
	ty
}

/// Builds the runtime type object for set iterators.
#[must_use]
pub fn set_iter_type(type_type: *const PyType) -> *mut PyType {
	static TYPE: LazyLock<usize> = LazyLock::new(|| {
		let mut ty = PyType::new(ptr::null(), "set_iterator", size_of::<PySetIter>());
		ty.tp_iternext = Some(set_iter_next_slot);
		ty.tp_iter = Some(set_iter_identity_slot);
		ty.tp_getattro = Some(crate::abstract_op::iterator_dunder_getattro);
		Box::into_raw(Box::new(ty)) as usize
	});
	let ty = *TYPE as *mut PyType;
	unsafe { install_type_type(ty, type_type) };
	ty
}

/// Traces mutable set elements.
pub unsafe extern "C" fn trace_set(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	let set = unsafe { &*object.cast::<PySet>() };
	for value in &set.entries {
		if !value.is_null() {
			visitor((*value).cast::<u8>());
		}
	}
}

/// Drops set-owned Rust storage.
pub unsafe extern "C" fn finalize_set(object: *mut u8) {
	if object.is_null() {
		return;
	}
	let set = unsafe { &mut *object.cast::<PySet>() };
	unsafe { ptr::drop_in_place(ptr::addr_of_mut!(set.entries)) };
	unsafe { ptr::drop_in_place(ptr::addr_of_mut!(set.buckets)) };
	unsafe { ptr::drop_in_place(ptr::addr_of_mut!(set.hashes)) };
}

/// Traces the set retained by a set iterator.
pub unsafe extern "C" fn trace_set_iter(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	let iter = unsafe { &*object.cast::<PySetIter>() };
	for object in [iter.set, iter.current, iter.next] {
		if !object.is_null() {
			visitor(object.cast::<u8>());
		}
	}
}

/// Initializes a freshly allocated mutable set object.
pub unsafe fn init_set(ptr: *mut PySet, ob_type: *const PyType, capacity: usize) {
	unsafe {
		ptr::write(ptr, PySet {
			ob_base: PyObjectHeader::new(ob_type),
			entries: Vec::with_capacity(capacity),
			buckets: Vec::with_capacity(bucket_capacity(capacity)),
			hashes:  Vec::new(),
			version: 0,
		});
	}
}

/// Initializes a freshly allocated set iterator.
pub unsafe fn init_set_iter(
	ptr: *mut PySetIter,
	ob_type: *const PyType,
	set: *mut PyObject,
	len: usize,
) {
	unsafe {
		ptr::write(ptr, PySetIter {
			ob_base: PyObjectHeader::new(ob_type),
			set,
			index: 0,
			current: ptr::null_mut(),
			next: ptr::null_mut(),
			version: 0,
			used: len,
			left: len,
		});
	}
}

/// Returns whether `object` is an exact mutable set.
#[must_use]
pub unsafe fn is_set(object: *mut PyObject) -> bool {
	(unsafe { type_name(object) }) == Some("set") && !unsafe { is_class_instance(object) }
}

/// Whether the type of `object` comes from a class statement, so that its name
/// says nothing about its layout.
pub(crate) unsafe fn is_class_instance(object: *mut PyObject) -> bool {
	crate::tag::is_heap(object)
		&& crate::types::type_::type_dispatches_python_dunders(unsafe { (*object).ob_type })
}

/// Returns whether `object` is a mutable set or frozenset.
#[must_use]
pub unsafe fn is_any_set(object: *mut PyObject) -> bool {
	unsafe { is_set(object) || crate::types::frozenset::is_frozenset(object) }
}

/// Borrows an exact mutable set mutably.
pub unsafe fn set_mut(object: *mut PyObject) -> Result<&'static mut PySet, String> {
	if !unsafe { is_set(object) } {
		return Err("expected set object".to_owned());
	}
	Ok(unsafe { &mut *object.cast::<PySet>() })
}

/// Borrows an exact mutable set immutably.
pub unsafe fn set_ref(object: *mut PyObject) -> Result<&'static PySet, String> {
	if !unsafe { is_set(object) } {
		return Err("expected set object".to_owned());
	}
	Ok(unsafe { &*object.cast::<PySet>() })
}

/// Returns an insertion-order snapshot of any supported set flavor.
pub unsafe fn entries_snapshot(object: *mut PyObject) -> Result<Rooted<*mut PyObject>, String> {
	match unsafe { type_name(object) } {
		Some("set") if unsafe { is_set(object) } => {
			let _guard = crate::sync::begin_critical_section(object);
			Ok(unsafe { set_ref(object)? }.entries.clone().into())
		},
		Some("frozenset") if unsafe { crate::types::frozenset::is_frozenset(object) } => unsafe {
			crate::types::frozenset::entries_snapshot(object)
		},
		_ => Err("expected set or frozenset object".to_owned()),
	}
}

/// Adds an element to a mutable set, preserving original insertion position for
/// duplicates.
///
/// Element hashing and equality may dispatch Python-level hooks (user code):
/// borrows are scoped so none lives across a dispatch, and the bucket insert
/// reuses the already-computed hash instead of rehashing the element.
pub unsafe fn set_add(set: *mut PyObject, item: *mut PyObject) -> Result<(), String> {
	if item.is_null() {
		return Err("set item is NULL".to_owned());
	}
	let hash = unsafe { hash_set_element(item)? };
	unsafe { set_add_hashed(set, item, hash) }
}

/// As [`set_add`], for an element with a known hash.
pub unsafe fn set_add_hashed(
	set: *mut PyObject,
	item: *mut PyObject,
	hash: isize,
) -> Result<(), String> {
	if unsafe { find_set_index(set, item, hash)? }.is_none() {
		let storage = unsafe { set_mut(set)? };
		ensure_set_insert_capacity(storage);
		let index = storage.entries.len();
		storage.entries.push(item);
		storage.hashes.push(hash);
		storage.version += 1;
		insert_bucket_hashed(&mut storage.buckets, hash, index);
	}
	Ok(())
}

/// Hashes a prospective set element, wrapping hash failures the way CPython
/// 3.14 reports them: `cannot use 'list' as a set element (unhashable type:
/// 'list')`.
pub unsafe fn hash_set_element(item: *mut PyObject) -> Result<isize, String> {
	unsafe { hash_object(item) }.map_err(|message| {
		if message.starts_with("unhashable type") {
			let name = unsafe { type_name(item) }.unwrap_or("object");
			format!("cannot use '{name}' as a set element ({message})")
		} else {
			message
		}
	})
}

/// Elements with the hashes they were added with, outside any set. They are
/// distinct unless [`Elements::push`] is used to add one that is there already.
///
/// No other code can reach them, so they stay the same while a comparison runs
/// Python code.
#[derive(Clone, Default)]
pub struct Elements {
	entries: Rooted<*mut PyObject>,
	hashes:  Vec<isize>,
	/// Lookup table, empty until it is needed.
	buckets: Vec<Option<usize>>,
}

impl Elements {
	/// The elements of a set or frozenset, all from one moment.
	pub unsafe fn of_set(set: *mut PyObject) -> Result<Self, String> {
		Ok(unsafe { Self::of_set_version(set)? }.0)
	}

	/// As [`Elements::of_set`], with the version of a mutable set.
	pub unsafe fn of_set_version(set: *mut PyObject) -> Result<(Self, u64), String> {
		let _guard = crate::sync::begin_critical_section(set);
		let (entries, hashes, version) = unsafe {
			if is_set(set) {
				let set = set_ref(set)?;
				(&set.entries, &set.hashes, set.version)
			} else {
				let set = crate::types::frozenset::frozenset_ref(set)?;
				(&set.entries, &set.hashes, 0)
			}
		};
		let elements =
			Self { entries: entries.clone().into(), hashes: hashes.clone(), buckets: Vec::new() };
		Ok((elements, version))
	}

	/// The keys of an exact dict, all from one moment.
	pub unsafe fn of_dict(dict: *mut PyObject) -> Result<Self, String> {
		let entries = unsafe { dict_entries_snapshot(dict)? };
		Ok(Self {
			entries: entries
				.iter()
				.map(|entry| entry.key)
				.collect::<Vec<_>>()
				.into(),
			hashes:  entries.iter().map(|entry| entry.hash).collect(),
			buckets: Vec::new(),
		})
	}

	/// Hashes `items`, which may be equal.
	pub unsafe fn hashed(items: Rooted<*mut PyObject>) -> Result<Self, String> {
		let hashes = items
			.iter()
			.map(|&item| unsafe { hash_set_element(item) })
			.collect::<Result<_, _>>()?;
		Ok(Self { entries: items, hashes, buckets: Vec::new() })
	}

	/// The first of each group of equal `items`. The caller keeps them alive.
	pub unsafe fn distinct(items: &[*mut PyObject]) -> Result<Self, String> {
		let mut elements =
			Self { entries: Vec::with_capacity(items.len()).into(), ..Self::default() };
		for &item in items {
			unsafe { elements.insert_item(item)? };
		}
		Ok(elements)
	}

	#[must_use]
	pub fn len(&self) -> usize {
		self.entries.len()
	}

	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	pub fn iter(&self) -> impl Iterator<Item = (*mut PyObject, isize)> + '_ {
		self
			.entries
			.iter()
			.copied()
			.zip(self.hashes.iter().copied())
	}

	/// Whether an element equal to `item`, which has `hash`, is among them.
	pub unsafe fn contains(&mut self, item: *mut PyObject, hash: isize) -> Result<bool, String> {
		Ok(unsafe { self.position(item, hash)? }.is_some())
	}

	unsafe fn position(
		&mut self,
		item: *mut PyObject,
		hash: isize,
	) -> Result<Option<usize>, String> {
		unsafe { self.position_where(item, hash, |_| true) }
	}

	/// As [`Elements::position`], among the elements whose index `is_there`.
	unsafe fn position_where(
		&mut self,
		item: *mut PyObject,
		hash: isize,
		is_there: impl Fn(usize) -> bool,
	) -> Result<Option<usize>, String> {
		if self.buckets.is_empty() {
			if self.len() <= SEARCHED_IN_ORDER {
				for index in 0..self.len() {
					if self.hashes[index] == hash
						&& is_there(index)
						&& unsafe { object_equal(self.entries[index], item)? }
					{
						return Ok(Some(index));
					}
				}
				return Ok(None);
			}
			self.buckets = bucket_table(&self.hashes, self.len());
		}
		unsafe { table_position(&self.entries, &self.hashes, &self.buckets, item, hash, is_there) }
	}

	/// Removes what is in `other`, and passes each element of `other` that is
	/// not among these to `missing`.
	///
	/// The elements of `other` are the ones looked up, which matters to an
	/// `__eq__` in Python. As each one is removed at once, no later one is
	/// compared with it.
	unsafe fn remove_shared(
		mut self,
		other: &Self,
		mut missing: impl FnMut(*mut PyObject, isize),
	) -> Result<Self, String> {
		let mut removed = Vec::new();
		for (item, hash) in other.iter() {
			let is_there = |index| !removed.get(index).is_some_and(|&removed| removed);
			if let Some(index) = unsafe { self.position_where(item, hash, is_there)? } {
				removed.resize(self.len(), false);
				removed[index] = true;
			} else {
				missing(item, hash);
			}
		}
		if !removed.is_empty() {
			let mut entries = removed.iter();
			self.entries.retain(|_| entries.next() == Some(&false));
			let mut hashes = removed.iter();
			self.hashes.retain(|_| hashes.next() == Some(&false));
			self.buckets = Vec::new();
		}
		Ok(self)
	}

	/// The elements that are not in `other`.
	pub unsafe fn without(self, other: &Self) -> Result<Self, String> {
		unsafe { self.remove_shared(other, |_, _| {}) }
	}

	/// The elements that are not in `other`, and those of `other` that are not
	/// among these.
	pub unsafe fn split(self, other: &Self) -> Result<(Self, Self), String> {
		let mut missing = Self::default();
		let rest = unsafe { self.remove_shared(other, |item, hash| missing.push(item, hash))? };
		Ok((rest, missing))
	}

	/// The first of each group of elements that are equal by now.
	pub unsafe fn into_distinct(self) -> Result<Self, String> {
		let mut elements = Self::default();
		for (item, hash) in self.iter() {
			unsafe { elements.insert(item, hash)? };
		}
		Ok(elements)
	}

	/// Adds the elements of `other`, which the caller knows to be missing.
	pub fn append(mut self, other: &Self) -> Self {
		for (item, hash) in other.iter() {
			self.push(item, hash);
		}
		self
	}

	/// Hashes `item` and adds it unless it is already there.
	pub unsafe fn insert_item(&mut self, item: *mut PyObject) -> Result<(), String> {
		if item.is_null() {
			return Err("set item is NULL".to_owned());
		}
		let hash = unsafe { hash_set_element(item)? };
		unsafe { self.insert(item, hash) }
	}

	/// Adds `item`, which has `hash`, unless it is already there.
	pub unsafe fn insert(&mut self, item: *mut PyObject, hash: isize) -> Result<(), String> {
		if !unsafe { self.contains(item, hash)? } {
			self.push(item, hash);
		}
		Ok(())
	}

	/// Adds `item` without looking whether it is there already.
	pub fn push(&mut self, item: *mut PyObject, hash: isize) {
		let index = self.len();
		self.entries.push(item);
		self.hashes.push(hash);
		if self.buckets.is_empty() {
			return;
		}
		if self.buckets.len() < bucket_capacity(index + 1) {
			self.buckets = bucket_table(&self.hashes, index + 1);
		} else {
			insert_bucket_hashed(&mut self.buckets, hash, index);
		}
	}

	/// The elements for which `keep` holds.
	pub fn filter(
		&self,
		mut keep: impl FnMut(*mut PyObject, isize) -> Result<bool, String>,
	) -> Result<Self, String> {
		let mut kept = Self::default();
		for (item, hash) in self.iter() {
			if keep(item, hash)? {
				kept.push(item, hash);
			}
		}
		Ok(kept)
	}

	/// The elements and their hashes, to be stored in an object at once: they
	/// are no longer collection roots.
	pub(crate) fn into_parts(self) -> (Vec<*mut PyObject>, Vec<isize>) {
		(self.entries.into_vec(), self.hashes)
	}
}

/// Up to this many elements are looked up without a table.
const SEARCHED_IN_ORDER: usize = 8;

/// The index of an element equal to `item`, which has `hash`, in a table that
/// cannot change meanwhile, if the index `is_there`. Comparing may run Python
/// code.
pub(crate) unsafe fn table_position(
	entries: &[*mut PyObject],
	hashes: &[isize],
	buckets: &[Option<usize>],
	item: *mut PyObject,
	hash: isize,
	is_there: impl Fn(usize) -> bool,
) -> Result<Option<usize>, String> {
	if buckets.is_empty() {
		return Ok(None);
	}
	let mut bucket = bucket_index(hash, buckets.len());
	while let Some(index) = buckets[bucket] {
		if hashes[index] == hash && is_there(index) && unsafe { object_equal(entries[index], item)? }
		{
			return Ok(Some(index));
		}
		bucket = (bucket + 1) & (buckets.len() - 1);
	}
	Ok(None)
}

/// Removes an element from a mutable set if present.
pub unsafe fn set_discard(set: *mut PyObject, item: *mut PyObject) -> Result<(), String> {
	unsafe { set_remove(set, item) }.map(|_| ())
}

/// Removes an element from a mutable set, reporting whether it was present.
///
/// CPython parity: the probe element is hashed (unhashable probes raise the
/// wrapped TypeError) and located through the bucket chain, with any
/// Python-level hook dispatch running outside the storage borrows.
pub unsafe fn set_remove(set: *mut PyObject, item: *mut PyObject) -> Result<bool, String> {
	if item.is_null() {
		return Err("set item is NULL".to_owned());
	}
	let hash = unsafe { hash_lookup(item)? };
	unsafe { set_remove_hashed(set, item, hash) }
}

/// As [`set_remove`], for an element with a known hash.
pub unsafe fn set_remove_hashed(
	set: *mut PyObject,
	item: *mut PyObject,
	hash: isize,
) -> Result<bool, String> {
	if let Some(index) = unsafe { find_set_index(set, item, hash)? } {
		unsafe { remove_entry(set, index)? };
		Ok(true)
	} else {
		Ok(false)
	}
}

/// Removes and returns the first insertion-order element, if any.
pub unsafe fn set_pop(set: *mut PyObject) -> Result<Option<*mut PyObject>, String> {
	if unsafe { set_ref(set)? }.entries.is_empty() {
		return Ok(None);
	}
	unsafe { remove_entry(set, 0) }.map(Some)
}

/// Replaces every element of a mutable set.
pub unsafe fn replace_elements(set: *mut PyObject, elements: Elements) -> Result<(), String> {
	let storage = unsafe { set_mut(set)? };
	(storage.entries, storage.hashes) = elements.into_parts();
	storage.buckets.clear();
	storage.version += 1;
	Ok(())
}

/// Removes the entry at `index`, which the caller has just looked up.
///
/// No element is hashed, so no Python code runs and the removal cannot fail
/// halfway.
unsafe fn remove_entry(set: *mut PyObject, index: usize) -> Result<*mut PyObject, String> {
	let storage = unsafe { set_mut(set)? };
	if index >= storage.entries.len() {
		return Err("set entry index is out of range".to_owned());
	}
	let value = storage.entries.remove(index);
	storage.hashes.remove(index);
	storage.version += 1;
	if storage.buckets.is_empty() {
		return Ok(value);
	}
	let buckets = &mut storage.buckets;
	let mut used = 0;
	let mut removed = None;
	for (position, bucket) in buckets.iter_mut().enumerate() {
		match bucket {
			None => continue,
			Some(DELETED) => {},
			Some(entry) if *entry == index => {
				*entry = DELETED;
				removed = Some(position);
			},
			Some(entry) if *entry > index => *entry -= 1,
			Some(_) => {},
		}
		used += 1;
	}
	if let Some(mut position) = removed {
		// A marker at the end of a probe chain is not needed.
		let mask = buckets.len() - 1;
		if buckets[(position + 1) & mask].is_none() {
			while buckets[position] == Some(DELETED) {
				buckets[position] = None;
				used -= 1;
				position = position.wrapping_sub(1) & mask;
			}
		}
	}
	// With few free buckets left, probing slows down.
	if used * 4 > buckets.len() * 3 {
		rebuild_set_buckets(storage);
	}
	Ok(value)
}

/// Removes every element from a mutable set.
pub unsafe fn set_clear(set: *mut PyObject) -> Result<(), String> {
	let set = unsafe { set_mut(set)? };
	set.entries.clear();
	set.buckets.clear();
	set.hashes.clear();
	set.version += 1;
	Ok(())
}

/// Returns true when `item` is present in any supported set flavor.
pub unsafe fn set_contains(set: *mut PyObject, item: *mut PyObject) -> Result<bool, String> {
	if item.is_null() {
		return Err("set item is NULL".to_owned());
	}
	let hash = unsafe { hash_lookup(item)? };
	unsafe { set_contains_hashed(set, item, hash) }
}

/// The hash to look `item` up with. As in CPython, a set finds an equal
/// frozenset.
unsafe fn hash_lookup(item: *mut PyObject) -> Result<isize, String> {
	if unsafe { is_set(item) } {
		let _guard = crate::sync::begin_critical_section(item);
		return Ok(crate::types::frozenset::hash_of_elements(unsafe { &set_ref(item)?.hashes }));
	}
	unsafe { hash_set_element(item) }
}

/// As [`set_contains`], for an element with a known hash.
pub unsafe fn set_contains_hashed(
	set: *mut PyObject,
	item: *mut PyObject,
	hash: isize,
) -> Result<bool, String> {
	if unsafe { is_set(set) } {
		let _guard = crate::sync::begin_critical_section(set);
		Ok(unsafe { find_set_index(set, item, hash)? }.is_some())
	} else {
		unsafe { crate::types::frozenset::frozenset_contains(set, item, hash) }
	}
}

/// The number of elements of a set or frozenset.
pub unsafe fn set_len(set: *mut PyObject) -> Result<usize, String> {
	if unsafe { is_set(set) } {
		let _guard = crate::sync::begin_critical_section(set);
		Ok(unsafe { set_ref(set)? }.entries.len())
	} else {
		Ok(unsafe { crate::types::frozenset::frozenset_ref(set)? }
			.entries
			.len())
	}
}

/// How many of `elements`, counted up to `limit`, have the hash of an element
/// of a mutable set. Runs no Python code.
pub unsafe fn known_hashes(
	set: *mut PyObject,
	elements: &Elements,
	limit: usize,
) -> Result<usize, String> {
	let _guard = crate::sync::begin_critical_section(set);
	unsafe { ensure_set_buckets(set)? };
	let storage = unsafe { set_ref(set)? };
	let is_known = |hash: isize| {
		let mut bucket = bucket_index(hash, storage.buckets.len());
		// All buckets can be in use by elements and removed ones.
		for _ in 0..storage.buckets.len() {
			let Some(index) = storage.buckets[bucket] else {
				break;
			};
			if index != DELETED && storage.hashes[index] == hash {
				return true;
			}
			bucket = (bucket + 1) & (storage.buckets.len() - 1);
		}
		false
	};
	Ok(elements
		.hashes
		.iter()
		.filter(|&&hash| is_known(hash))
		.take(limit)
		.count())
}

/// Whether every element of one set or frozenset is in another.
pub unsafe fn set_is_subset(left: *mut PyObject, right: *mut PyObject) -> Result<bool, String> {
	let _guard = crate::sync::begin_critical_section2(left, right);
	if unsafe { set_len(left)? > set_len(right)? } {
		return Ok(false);
	}
	for (item, hash) in unsafe { Elements::of_set(left)? }.iter() {
		if !unsafe { set_contains_hashed(right, item, hash)? } {
			return Ok(false);
		}
	}
	Ok(true)
}

/// Shared `tp_richcmp` slot for sets and frozensets.
///
/// Implements CPython's content-based subset/superset comparison semantics
/// across both set flavors; a non-set right operand defers with
/// `NotImplemented` so reflected dispatch and the identity fallback can run.
pub unsafe extern "C" fn set_richcmp_slot(
	left: *mut PyObject,
	right: *mut PyObject,
	op: c_int,
) -> *mut PyObject {
	if unsafe { !is_any_set(left) || !is_any_set(right) } {
		return unsafe { crate::abi::pon_not_implemented() };
	}
	match unsafe { set_richcmp_bool(left, right, op) } {
		Ok(value) => unsafe { crate::abi::pon_const_bool(c_int::from(value)) },
		Err(message) => crate::abi::return_null_with_error(message),
	}
}

unsafe fn set_richcmp_bool(
	left: *mut PyObject,
	right: *mut PyObject,
	op: c_int,
) -> Result<bool, String> {
	use crate::abstract_op::{RICH_EQ, RICH_GE, RICH_GT, RICH_LE, RICH_LT, RICH_NE};

	let _guard = crate::sync::begin_critical_section2(left, right);
	let (left_len, right_len) = unsafe { (set_len(left)?, set_len(right)?) };
	let op = u8::try_from(op).map_err(|_| "unknown rich comparison operation".to_owned())?;
	unsafe {
		match op {
			RICH_EQ => Ok(left_len == right_len && set_is_subset(left, right)?),
			RICH_NE => Ok(left_len != right_len || !set_is_subset(left, right)?),
			RICH_LE => set_is_subset(left, right),
			RICH_GE => set_is_subset(right, left),
			RICH_LT => Ok(left_len < right_len && set_is_subset(left, right)?),
			RICH_GT => Ok(right_len < left_len && set_is_subset(right, left)?),
			_ => Err("unknown rich comparison operation".to_owned()),
		}
	}
}

/// Locates `item`'s entry index for `hash`, building the bucket table first if
/// needed. The caller holds the critical section of the set.
///
/// Like the dict lookup: comparisons that need Python code run with no storage
/// borrow held, a match is checked against the storage again, and a change to
/// the elements restarts the search (CPython `lookdict`'s `goto restart`
/// discipline).
unsafe fn find_set_index(
	set: *mut PyObject,
	item: *mut PyObject,
	hash: isize,
) -> Result<Option<usize>, String> {
	// See the dict lookup.
	let mut unequal: Option<Rooted<*mut PyObject>> = None;
	'restart: loop {
		// Also on a restart: a comparison may have emptied the table.
		unsafe { ensure_set_buckets(set)? };
		let mut deferred: Vec<(usize, *mut PyObject)> = Vec::new();
		let version;
		{
			let storage = unsafe { set_ref(set)? };
			version = storage.version;
			let mut bucket = bucket_index(hash, storage.buckets.len());
			for _ in 0..storage.buckets.len() {
				let Some(index) = storage.buckets[bucket] else {
					break;
				};
				if index != DELETED && storage.hashes[index] == hash {
					let entry = storage.entries[index];
					match unsafe { object_equal_structural(entry, item) } {
						Some(Ok(true)) => return Ok(Some(index)),
						Some(Ok(false)) => {},
						Some(Err(message)) => return Err(message),
						None
							if unequal
								.as_ref()
								.is_some_and(|entries| entries.contains(&entry)) => {},
						None => deferred.push((index, entry)),
					}
				}
				bucket = (bucket + 1) & (storage.buckets.len() - 1);
			}
			if deferred.is_empty() {
				return Ok(None);
			}
		}
		let _deferred_guard = crate::abi::scoped_roots(&raw const deferred);
		for (position, &(index, entry)) in deferred.iter().enumerate() {
			let equal = unsafe { dispatch_user_eq(entry, item)? };
			let storage = unsafe { set_ref(set)? };
			if equal {
				let index = if storage.version == version {
					Some(index)
				} else {
					position_of_entry(storage, entry, hash)
				};
				if index.is_some() {
					return Ok(index);
				}
			}
			if storage.version != version {
				let compared = position + usize::from(!equal);
				unequal
					.get_or_insert_with(Rooted::new)
					.extend(deferred[..compared].iter().map(|&(_, entry)| entry));
				continue 'restart;
			}
		}
		return Ok(None);
	}
}

/// The index of exactly the object `entry`. Runs no Python code.
fn position_of_entry(storage: &PySet, entry: *mut PyObject, hash: isize) -> Option<usize> {
	if storage.buckets.is_empty() {
		return None;
	}
	let mut bucket = bucket_index(hash, storage.buckets.len());
	for _ in 0..storage.buckets.len() {
		let index = storage.buckets[bucket]?;
		if index != DELETED && storage.entries[index] == entry {
			return Some(index);
		}
		bucket = (bucket + 1) & (storage.buckets.len() - 1);
	}
	None
}

/// Gives the set a bucket table with room for its elements.
unsafe fn ensure_set_buckets(set: *mut PyObject) -> Result<(), String> {
	let storage = unsafe { set_mut(set)? };
	if storage.buckets.len() < bucket_capacity(storage.entries.len()) {
		rebuild_set_buckets(storage);
	}
	Ok(())
}

fn ensure_set_insert_capacity(set: &mut PySet) {
	let occupied_after_insert = set.entries.len().saturating_add(1);
	if occupied_after_insert.saturating_mul(3) >= set.buckets.len().saturating_mul(2) {
		set.buckets = bucket_table(&set.hashes, occupied_after_insert);
	}
}

fn rebuild_set_buckets(set: &mut PySet) {
	set.buckets = bucket_table(&set.hashes, set.entries.len());
}

/// A table of the elements with these `hashes`, with room for `len` elements.
pub(crate) fn bucket_table(hashes: &[isize], len: usize) -> Vec<Option<usize>> {
	let mut buckets = vec![None; bucket_capacity(len)];
	for (index, &hash) in hashes.iter().enumerate() {
		insert_bucket_hashed(&mut buckets, hash, index);
	}
	buckets
}

/// Places `index` into the bucket chain for a known hash. Runs no Python code,
/// so it is usable under the runtime lock. The table must have a free bucket.
fn insert_bucket_hashed(buckets: &mut [Option<usize>], hash: isize, index: usize) {
	let mut bucket = bucket_index(hash, buckets.len());
	while !matches!(buckets[bucket], None | Some(DELETED)) {
		bucket = (bucket + 1) & (buckets.len() - 1);
	}
	buckets[bucket] = Some(index);
}

/// Marks the bucket of a removed entry, so that probing goes on past it.
const DELETED: usize = usize::MAX;

fn bucket_capacity(len: usize) -> usize {
	len.saturating_mul(2).max(8).next_power_of_two()
}

fn bucket_index(hash: isize, bucket_count: usize) -> usize {
	(hash as usize) & (bucket_count - 1)
}

unsafe extern "C" fn set_len_slot(object: *mut PyObject) -> isize {
	match unsafe { set_ref(object) } {
		Ok(set) => isize::try_from(set.entries.len()).unwrap_or(isize::MAX),
		Err(_) => -1,
	}
}

unsafe extern "C" fn set_contains_slot(object: *mut PyObject, item: *mut PyObject) -> c_int {
	let _guard = crate::sync::begin_critical_section(object);
	match unsafe { set_contains(object, item) } {
		Ok(true) => 1,
		Ok(false) => 0,
		Err(_) => -1,
	}
}

unsafe extern "C" fn set_iter_slot(object: *mut PyObject) -> *mut PyObject {
	unsafe { crate::abi::map::pon_set_iter(object) }
}

/// `iter(it) is it`: set iterators are their own iterator.
unsafe extern "C" fn set_iter_identity_slot(iterator: *mut PyObject) -> *mut PyObject {
	iterator
}

unsafe extern "C" fn set_iter_next_slot(iterator: *mut PyObject) -> *mut PyObject {
	unsafe { crate::abi::map::pon_set_iter_next(iterator) }
}

unsafe extern "C" fn set_union_slot(left: *mut PyObject, right: *mut PyObject) -> *mut PyObject {
	unsafe { crate::abi::map::set_operator(crate::abi::map::pon_set_union, left, right) }
}

unsafe extern "C" fn set_intersection_slot(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_operator(crate::abi::map::pon_set_intersection, left, right) }
}

unsafe extern "C" fn set_difference_slot(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_operator(crate::abi::map::pon_set_difference, left, right) }
}

unsafe extern "C" fn set_symmetric_difference_slot(
	left: *mut PyObject,
	right: *mut PyObject,
) -> *mut PyObject {
	unsafe {
		crate::abi::map::set_operator(crate::abi::map::pon_set_symmetric_difference, left, right)
	}
}

unsafe extern "C" fn set_inplace_union_slot(
	set: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_inplace_operator("update", set, other) }
}

unsafe extern "C" fn set_inplace_intersection_slot(
	set: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_inplace_operator("intersection_update", set, other) }
}

unsafe extern "C" fn set_inplace_symmetric_difference_slot(
	set: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_inplace_operator("symmetric_difference_update", set, other) }
}

unsafe extern "C" fn set_inplace_difference_slot(
	set: *mut PyObject,
	other: *mut PyObject,
) -> *mut PyObject {
	unsafe { crate::abi::map::set_inplace_operator("difference_update", set, other) }
}

unsafe extern "C" fn set_getattro_slot(
	object: *mut PyObject,
	name: *mut PyObject,
) -> *mut PyObject {
	let Some(name) = (unsafe { type_::unicode_text(name) }) else {
		return crate::abi::return_null_with_error("set attribute name must be str");
	};
	match name {
		"add"
		| "discard"
		| "union"
		| "intersection"
		| "intersection_update"
		| "difference"
		| "difference_update"
		| "symmetric_difference"
		| "symmetric_difference_update"
		| "update"
		| "issubset"
		| "issuperset"
		| "isdisjoint"
		| "__contains__"
		| "__iter__"
		| "copy"
		| "remove"
		| "clear"
		| "pop"
		| "__reduce__"
		| "__reduce_ex__" => unsafe { crate::abi::map::pon_set_bound_method(object, name) },
		"__doc__" => unsafe { crate::abi::pon_none() },
		_ => crate::descr::native_instance_surface_attr(object, name),
	}
}

unsafe fn install_type_type(ty: *mut PyType, type_type: *const PyType) {
	if !ty.is_null() && !type_type.is_null() {
		unsafe { (*ty).ob_base.ob_type = type_type };
	}
}

const _: () = {
	assert!(offset_of!(PySet, ob_base) == 0);
	assert!(offset_of!(PySetIter, ob_base) == 0);
};

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		abi::{map::pon_build_set, pon_const_str, pon_runtime_init},
		thread_state::test_state_lock,
	};

	#[track_caller]
	fn str_object(text: &str) -> *mut PyObject {
		let object = unsafe { pon_const_str(text.as_ptr(), text.len()) };
		assert!(!object.is_null(), "failed to allocate test str {text:?}");
		object
	}

	#[test]
	fn distinct_elements_keep_the_first_of_equal_items() {
		let _guard = test_state_lock();
		unsafe {
			assert_eq!(pon_runtime_init(), 0);

			let items = [str_object("x"), str_object("x2"), str_object("x")];
			assert_ne!(items[0], items[2], "equal items must be distinct objects");
			let elements = Elements::distinct(&items).expect("distinct elements");
			let entries: Vec<_> = elements.iter().map(|(item, _)| item).collect();
			assert_eq!(entries, items[..2]);
		}
	}

	#[test]
	fn elements_keep_the_hashes_they_were_added_with() {
		// A set never hashes an element again. With a wrong hash, an equal probe
		// must miss, before and after the element is copied to another set.
		let _guard = test_state_lock();
		unsafe {
			assert_eq!(pon_runtime_init(), 0);

			let element = str_object("x");
			let hash = hash_set_element(element).expect("hash 'x'").wrapping_add(1);
			let mut set = pon_build_set(core::ptr::null_mut(), 0);
			for _ in 0..2 {
				let mut elements = Elements::default();
				elements.push(element, hash);
				replace_elements(set, elements).expect("replace elements");
				assert!(!set_contains(set, str_object("x")).expect("probe 'x'"));
				assert!(set_contains_hashed(set, element, hash).expect("probe with the hash"));
				set = crate::abi::map::pon_set_union(set, set);
				assert!(!set.is_null());
			}
		}
	}
}
