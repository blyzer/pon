//! Counting global allocator for the `PON_GC_STATS` malloc section.
//!
//! `PON_GC_STATS` counts GC heap blocks only. Everything else lives in the
//! system allocator: list and dict backing buffers, leaked `Box`es for types,
//! namespaces and iterators, interpreter tables. Those never appear in the heap
//! census, so a process can sit at several GiB while the census reports a few
//! hundred MiB. This allocator counts them.
//!
//! It is opt-in: build `pon` with `--features alloc-stats`, which registers
//! [`CountingAlloc`] as the global allocator. It counts from process start (an
//! allocator cannot read an environment variable without allocating), so normal
//! builds are unaffected. With the feature off every counter stays zero and the
//! report omits the section.

use std::{
	alloc::{GlobalAlloc, Layout, System},
	sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

/// Power-of-two size classes: bucket `n` holds sizes in `[2^n, 2^(n+1))`.
const BUCKETS: usize = 40;

static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE_COUNT: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);
static BUCKET_COUNT: [AtomicUsize; BUCKETS] = [const { AtomicUsize::new(0) }; BUCKETS];
static BUCKET_BYTES: [AtomicUsize; BUCKETS] = [const { AtomicUsize::new(0) }; BUCKETS];

/// Global allocator that forwards to [`System`] and counts live allocations.
pub struct CountingAlloc;

fn bucket(size: usize) -> usize {
	let size = size.max(1);
	((usize::BITS - 1 - size.leading_zeros()) as usize).min(BUCKETS - 1)
}

fn record_alloc(size: usize) {
	let live = LIVE_BYTES.fetch_add(size, Relaxed) + size;
	LIVE_COUNT.fetch_add(1, Relaxed);
	PEAK_BYTES.fetch_max(live, Relaxed);
	let b = bucket(size);
	BUCKET_COUNT[b].fetch_add(1, Relaxed);
	BUCKET_BYTES[b].fetch_add(size, Relaxed);
}

fn record_free(size: usize) {
	LIVE_BYTES.fetch_sub(size, Relaxed);
	LIVE_COUNT.fetch_sub(1, Relaxed);
	let b = bucket(size);
	BUCKET_COUNT[b].fetch_sub(1, Relaxed);
	BUCKET_BYTES[b].fetch_sub(size, Relaxed);
}

// SAFETY: every method forwards to `System` unchanged and only adds counting,
// which neither allocates nor touches the returned memory.
unsafe impl GlobalAlloc for CountingAlloc {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		let ptr = unsafe { System.alloc(layout) };
		if !ptr.is_null() {
			record_alloc(layout.size());
			crate::allocsites::on_alloc(ptr, layout.size());
		}
		ptr
	}

	unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
		let ptr = unsafe { System.alloc_zeroed(layout) };
		if !ptr.is_null() {
			record_alloc(layout.size());
			crate::allocsites::on_alloc(ptr, layout.size());
		}
		ptr
	}

	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		crate::allocsites::on_free(ptr);
		unsafe { System.dealloc(ptr, layout) };
		record_free(layout.size());
	}

	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
		// Forget the old block before the allocator can hand its address out again.
		crate::allocsites::on_free(ptr);
		let new = unsafe { System.realloc(ptr, layout, new_size) };
		if !new.is_null() {
			record_free(layout.size());
			record_alloc(new_size);
			crate::allocsites::on_alloc(new, new_size);
		}
		new
	}
}

/// One non-empty size class of the live allocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SizeClass {
	/// Lower bound of the class, `2^shift` bytes.
	pub shift: u32,
	pub count: usize,
	pub bytes: usize,
}

/// Point-in-time view of the counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
	pub live_bytes: usize,
	pub live_count: usize,
	pub peak_bytes: usize,
	/// Non-empty classes, largest `bytes` first.
	pub classes:    Vec<SizeClass>,
}

impl Snapshot {
	/// Whether the counting allocator is registered (it has seen allocations).
	pub(crate) fn active(&self) -> bool {
		self.live_count != 0
	}
}

pub(crate) fn snapshot() -> Snapshot {
	let mut classes = (0..BUCKETS)
		.filter_map(|b| {
			let count = BUCKET_COUNT[b].load(Relaxed);
			(count != 0).then(|| SizeClass {
				shift: b as u32,
				count,
				bytes: BUCKET_BYTES[b].load(Relaxed),
			})
		})
		.collect::<Vec<_>>();
	classes.sort_by(|a, b| b.bytes.cmp(&a.bytes));
	Snapshot {
		live_bytes: LIVE_BYTES.load(Relaxed),
		live_count: LIVE_COUNT.load(Relaxed),
		peak_bytes: PEAK_BYTES.load(Relaxed),
		classes,
	}
}

/// `VmSize`, `VmRSS` and `VmHWM` of this process in bytes (Linux only).
pub(crate) fn process_memory() -> Option<(usize, usize, usize)> {
	let status = std::fs::read_to_string("/proc/self/status").ok()?;
	let field = |name: &str| -> Option<usize> {
		let line = status.lines().find(|l| l.starts_with(name))?;
		let kib: usize = line.split_whitespace().nth(1)?.parse().ok()?;
		Some(kib * 1024)
	};
	Some((field("VmSize:")?, field("VmRSS:")?, field("VmHWM:")?))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn bucket_is_floor_log2_and_clamped() {
		assert_eq!(bucket(0), 0);
		assert_eq!(bucket(1), 0);
		assert_eq!(bucket(2), 1);
		assert_eq!(bucket(3), 1);
		assert_eq!(bucket(4096), 12);
		assert_eq!(bucket(4097), 12);
		assert_eq!(bucket(usize::MAX), BUCKETS - 1);
	}

	#[test]
	fn counting_allocator_balances_alloc_free_and_realloc() {
		let counting = CountingAlloc;
		let layout = Layout::from_size_align(1000, 8).unwrap();
		let before = snapshot();
		// SAFETY: the layout is non-zero and the pointer is freed with the layout it
		// was last allocated with.
		unsafe {
			let p = counting.alloc(layout);
			assert!(!p.is_null());
			let p = counting.realloc(p, layout, 5000);
			assert!(!p.is_null());
			counting.dealloc(p, Layout::from_size_align(5000, 8).unwrap());
		}
		let after = snapshot();
		// Other test threads allocate through `System` directly, not through
		// `CountingAlloc`, so only this test moves the counters.
		assert_eq!(after.live_bytes, before.live_bytes);
		assert_eq!(after.live_count, before.live_count);
		assert!(after.peak_bytes >= before.live_bytes + 5000);
	}
}
