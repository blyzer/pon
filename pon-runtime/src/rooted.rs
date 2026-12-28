//! Heap buffers of object pointers that the collector can see.
//!
//! The collector scans stacks, not Rust heap buffers. A `Vec` of values taken
//! from an iterable is often their only holder, so a collection during a later
//! `__eq__` or `__add__` freed them. Helpers that collect values return a
//! [`Rooted`] buffer, which keeps its contents alive until it is dropped, also
//! while it is being iterated by value.

use core::ops::{Deref, DerefMut};

use crate::abi::{ScopedRootSource, ScopedRootsGuard, scoped_roots};

/// A `Vec<T>` whose object pointers are collection roots of this thread.
pub struct Rooted<T: 'static>
where
	Vec<T>: ScopedRootSource,
{
	/// Dropped before the buffer it points at.
	_guard: ScopedRootsGuard,
	/// Boxed, so that moving this struct does not move the registered `Vec`.
	items:  Box<Vec<T>>,
}

impl<T> Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	pub fn new() -> Self {
		Vec::new().into()
	}

	/// The plain buffer, for storing into an object at once. Its contents are no
	/// longer rooted, so no Python may run and no collection may start before
	/// they are reachable from elsewhere.
	pub fn into_vec(mut self) -> Vec<T> {
		core::mem::take(&mut *self.items)
	}
}

impl<T: Clone> Clone for Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	fn clone(&self) -> Self {
		self.items.to_vec().into()
	}
}

impl<T> Default for Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	fn default() -> Self {
		Self::new()
	}
}

impl<T> From<Vec<T>> for Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	fn from(items: Vec<T>) -> Self {
		let items = Box::new(items);
		Self { _guard: scoped_roots(&raw const *items), items }
	}
}

impl<T> FromIterator<T> for Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	/// The buffer is registered once it is full, so `iter` must not run Python.
	fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
		iter.into_iter().collect::<Vec<T>>().into()
	}
}

impl<T> Deref for Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	type Target = Vec<T>;

	fn deref(&self) -> &Vec<T> {
		&self.items
	}
}

impl<T> DerefMut for Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	fn deref_mut(&mut self) -> &mut Vec<T> {
		&mut self.items
	}
}

impl<T: Copy> IntoIterator for Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	type IntoIter = RootedIter<T>;
	type Item = T;

	fn into_iter(self) -> RootedIter<T> {
		RootedIter { back: self.items.len(), front: 0, items: self }
	}
}

impl<'a, T> IntoIterator for &'a Rooted<T>
where
	Vec<T>: ScopedRootSource,
{
	type IntoIter = core::slice::Iter<'a, T>;
	type Item = &'a T;

	fn into_iter(self) -> Self::IntoIter {
		self.items.iter()
	}
}

/// Iterates a [`Rooted`] buffer by value and keeps all of it alive meanwhile.
pub struct RootedIter<T: 'static>
where
	Vec<T>: ScopedRootSource,
{
	items: Rooted<T>,
	front: usize,
	back:  usize,
}

impl<T: Copy> Iterator for RootedIter<T>
where
	Vec<T>: ScopedRootSource,
{
	type Item = T;

	fn next(&mut self) -> Option<T> {
		if self.front == self.back {
			return None;
		}
		let item = self.items[self.front];
		self.front += 1;
		Some(item)
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		let left = self.back - self.front;
		(left, Some(left))
	}
}

impl<T: Copy> DoubleEndedIterator for RootedIter<T>
where
	Vec<T>: ScopedRootSource,
{
	fn next_back(&mut self) -> Option<T> {
		if self.front == self.back {
			return None;
		}
		self.back -= 1;
		Some(self.items[self.back])
	}
}

impl<T: Copy> ExactSizeIterator for RootedIter<T> where Vec<T>: ScopedRootSource {}
