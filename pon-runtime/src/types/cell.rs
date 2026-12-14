//! Closure cell implementation.
//!
//! Cells are deliberately tiny: they hold one boxed `PyObject` pointer and
//! expose get/set/delete helpers with explicit error returns, matching Python
//! closure by-reference mutation.
//!
//! Cells are GC allocations. A cell that lived in leaked `Box` memory was
//! invisible to the collector: a value reachable only through a cell held by a
//! running frame (the enclosing function, before any inner function exists)
//! was swept while the frame could still read it. As a heap object the cell is
//! found by the conservative stack scan or a function's closure list, and its
//! trace function keeps the value alive; an unreferenced cell is reclaimed.

use std::{mem, ptr};

use pon_gc::{GcTypeInfo, TypeId};

use crate::object::PyObject;

/// GC type id of [`PyCell`].
pub const TYPE_ID_CELL: TypeId = TypeId(40);

/// Function-closure cell storing one boxed Python value.
#[repr(C)]
#[derive(Debug)]
pub struct PyCell {
	value: *mut PyObject,
}

impl PyCell {
	/// Create a new closure cell.
	#[must_use]
	pub fn new(value: *mut PyObject) -> Self {
		Self { value }
	}

	/// Return the current value or `None` when the cell is empty.
	#[must_use]
	pub fn get(&self) -> Option<*mut PyObject> {
		(!self.value.is_null()).then_some(self.value)
	}

	/// Store a new boxed value in the cell.
	pub fn set(&mut self, value: *mut PyObject) -> Result<(), String> {
		if value.is_null() {
			return Err("cannot store NULL in a closure cell".to_owned());
		}
		self.value = value;
		Ok(())
	}

	/// Empty the cell, used by `del` on a cell variable.
	pub fn delete(&mut self) {
		self.value = ptr::null_mut();
	}
}

/// Reports the value a cell holds to the collector.
unsafe extern "C" fn trace_cell(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	if object.is_null() {
		return;
	}
	// SAFETY: The collector only calls this for live blocks of `TYPE_ID_CELL`,
	// which `alloc_cell` initialized as a `PyCell`.
	let value = unsafe { (*object.cast::<PyCell>()).value };
	if !value.is_null() {
		visitor(value.cast::<u8>());
	}
}

/// Allocate a closure cell on the GC heap.
///
/// The returned pointer is only kept alive by being reachable from a root, a
/// traced object or the conservative stack scan, like any other heap object.
pub fn alloc_cell(value: *mut PyObject) -> Result<*mut PyCell, String> {
	let info =
		GcTypeInfo { size: mem::size_of::<PyCell>(), trace: trace_cell, finalize: None };
	let block = crate::abi::alloc_gc_object(TYPE_ID_CELL, info)?.cast::<PyCell>();
	// SAFETY: `alloc_gc_object` returned a zeroed block of `size_of::<PyCell>()`.
	unsafe {
		ptr::write(block, PyCell::new(value));
	}
	Ok(block)
}

/// Read a cell value.
pub unsafe fn cell_get(cell: *mut PyCell) -> Result<*mut PyObject, String> {
	if cell.is_null() {
		return Err("closure cell pointer is null".to_owned());
	}
	// SAFETY: The caller supplied a live cell pointer.
	unsafe {
		(*cell)
			.get()
			.ok_or_else(|| "free variable referenced before assignment".to_owned())
	}
}

/// Write a cell value.
pub unsafe fn cell_set(cell: *mut PyCell, value: *mut PyObject) -> Result<(), String> {
	if cell.is_null() {
		return Err("closure cell pointer is null".to_owned());
	}
	// SAFETY: The caller supplied a live cell pointer.
	unsafe { (*cell).set(value) }
}

/// Delete a cell value.
pub unsafe fn cell_delete(cell: *mut PyCell) -> Result<(), String> {
	if cell.is_null() {
		return Err("closure cell pointer is null".to_owned());
	}
	// SAFETY: The caller supplied a live cell pointer.
	unsafe {
		(*cell).delete();
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cell_mutates_by_reference() {
		let first = 0x10usize as *mut PyObject;
		let second = 0x20usize as *mut PyObject;
		let mut storage = PyCell::new(first);
		let cell = &raw mut storage;
		unsafe {
			assert_eq!(cell_get(cell).unwrap(), first);
			cell_set(cell, second).unwrap();
			assert_eq!(cell_get(cell).unwrap(), second);
			cell_delete(cell).unwrap();
			assert!(cell_get(cell).unwrap_err().contains("before assignment"));
		}
	}
}
