//! Allocation-site sampling for the counting allocator (`alloc-stats`).
//!
//! [`crate::allocstats`] says how much memory the system allocator holds, by
//! size class. This module says who asked for it: every `interval` bytes of
//! allocation it records the call stack of the allocation that crossed the
//! threshold, and follows that block until it is freed. A site's live total is
//! therefore an estimate (each sample stands for `interval` bytes, or the whole
//! allocation when it is larger), which is plenty to separate a 2 GiB owner
//! from a 20 MiB one.
//!
//! The interval defaults to 256 KiB. `PON_ALLOC_SAMPLE_KIB=<n>` changes it and
//! `PON_ALLOC_SAMPLE_KIB=0` turns sampling off.
//!
//! Everything here runs inside the global allocator, so it takes no locks and
//! allocates nothing: fixed static tables, atomics, and a per-thread
//! re-entrancy flag (glibc's `backtrace` may allocate the first time it runs).

use std::{
	cell::Cell,
	ffi::c_void,
	sync::atomic::{
		AtomicU64, AtomicUsize,
		Ordering::{Acquire, Relaxed, Release},
	},
};

/// Frames kept per site, after the allocator's own frames are skipped.
const FRAMES: usize = 14;
/// Frames dropped from the top of every captured stack (this module, the
/// allocator wrapper, `__rust_alloc`).
const SKIP: usize = 2;
const SITES: usize = 1 << 15;
/// Frames that identify a site. Deeper frames are kept for display but not
/// hashed, so the same allocation reached through slightly different callers
/// (the JIT recurses) lands in one row.
const KEY_FRAMES: usize = 8;
const SLOTS: usize = 1 << 16;
/// How many slots a pointer may be displaced from its home slot.
const PROBE: usize = 8;
const DEFAULT_INTERVAL: usize = 256 * 1024;
const EMPTY: usize = 0;
const TOMBSTONE: usize = 1;
/// `Site::hash` while its frames are being written.
const PENDING: u64 = u64::MAX;

struct Site {
	hash:    AtomicU64,
	frames:  [AtomicUsize; FRAMES],
	/// Estimated bytes currently live that came from this stack.
	live:    AtomicUsize,
	/// Samples currently live.
	samples: AtomicUsize,
	/// Estimated bytes ever allocated from this stack.
	total:   AtomicUsize,
}

impl Site {
	const fn new() -> Self {
		Self {
			hash:    AtomicU64::new(0),
			frames:  [const { AtomicUsize::new(0) }; FRAMES],
			live:    AtomicUsize::new(0),
			samples: AtomicUsize::new(0),
			total:   AtomicUsize::new(0),
		}
	}
}

static SITE_TABLE: [Site; SITES] = [const { Site::new() }; SITES];
/// Pointers of sampled blocks that are still live; parallel to the two arrays
/// below.
static SLOT_PTR: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(EMPTY) }; SLOTS];
static SLOT_SITE: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static SLOT_WEIGHT: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
/// Sampled blocks currently live; lets `dealloc` skip the table when it is 0.
static LIVE_SLOTS: AtomicUsize = AtomicUsize::new(0);
static DROPPED: AtomicUsize = AtomicUsize::new(0);
/// Of those, samples lost because the site table was full.
static SITES_FULL: AtomicUsize = AtomicUsize::new(0);
/// Bytes allocated since the last sample.
static CREDIT: AtomicUsize = AtomicUsize::new(0);
/// 0 = not read yet, otherwise `interval + 1`, with `usize::MAX` meaning off.
static CONFIG: AtomicUsize = AtomicUsize::new(0);

thread_local! {
	static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn interval() -> Option<usize> {
	let cached = CONFIG.load(Relaxed);
	if cached != 0 {
		return (cached != usize::MAX).then(|| cached - 1);
	}
	let mut value = DEFAULT_INTERVAL;
	// SAFETY: `getenv` neither allocates nor retains the pointer, and the name is
	// NUL terminated.
	let raw = unsafe { libc::getenv(c"PON_ALLOC_SAMPLE_KIB".as_ptr()) };
	if !raw.is_null() {
		// SAFETY: `getenv` returned a valid C string.
		let text = unsafe { std::ffi::CStr::from_ptr(raw) }.to_bytes();
		let mut kib = 0usize;
		let mut ok = !text.is_empty();
		for &byte in text {
			if byte.is_ascii_digit() {
				kib = kib
					.saturating_mul(10)
					.saturating_add(usize::from(byte - b'0'));
			} else {
				ok = false;
			}
		}
		if ok {
			value = kib.saturating_mul(1024);
		}
	}
	let cell = if value == 0 { usize::MAX } else { value + 1 };
	CONFIG.store(cell, Relaxed);
	(value != 0).then_some(value)
}

/// Home slot of a pointer. Large blocks are page aligned, so `ptr >> 4` alone
/// would send them all to a few hundred slots; mix the bits first.
fn slot_home(ptr: usize) -> usize {
	(((ptr as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40) as usize) % SLOTS
}

fn hash_frames(frames: &[usize]) -> u64 {
	let mut h = 0xcbf2_9ce4_8422_2325u64;
	for &frame in &frames[..frames.len().min(KEY_FRAMES)] {
		h ^= frame as u64;
		h = h.wrapping_mul(0x0100_0000_01b3);
	}
	(h | 1) & !(1 << 63)
}

fn site_for(frames: &[usize]) -> Option<usize> {
	let hash = hash_frames(frames);
	let mut index = (hash as usize) % SITES;
	for _ in 0..SITES {
		let site = &SITE_TABLE[index];
		let seen = site.hash.load(Acquire);
		if seen == hash {
			return Some(index);
		}
		if seen == 0
			&& site
				.hash
				.compare_exchange(0, PENDING, Acquire, Acquire)
				.is_ok()
		{
			for (slot, &frame) in site.frames.iter().zip(frames) {
				slot.store(frame, Relaxed);
			}
			// Publish the frames before any reader can match on the hash. A thread that
			// meets `PENDING` probes on and may create a duplicate site, which only
			// splits one stack across two rows.
			site.hash.store(hash, Release);
			return Some(index);
		}
		index = (index + 1) % SITES;
	}
	None
}

/// Takes the sampling credit for an allocation of `size` bytes; returns the
/// weight of the sample it earns, if any.
fn take_credit(credit: &AtomicUsize, size: usize, interval: usize) -> Option<usize> {
	let mut current = credit.load(Relaxed);
	loop {
		let total = current.saturating_add(size);
		if total < interval {
			match credit.compare_exchange_weak(current, total, Relaxed, Relaxed) {
				Ok(_) => return None,
				Err(seen) => current = seen,
			}
		} else {
			let crossings = total / interval;
			match credit.compare_exchange_weak(current, total % interval, Relaxed, Relaxed) {
				Ok(_) => return Some(crossings * interval),
				Err(seen) => current = seen,
			}
		}
	}
}

/// Called by the counting allocator after a successful allocation.
pub(crate) fn on_alloc(ptr: *mut u8, size: usize) {
	let Some(interval) = interval() else { return };
	let Some(weight) = take_credit(&CREDIT, size, interval) else {
		return;
	};
	if BUSY.with(|busy| busy.replace(true)) {
		return;
	}
	record(ptr as usize, weight);
	BUSY.with(|busy| busy.set(false));
}

fn record(ptr: usize, weight: usize) {
	let mut raw = [std::ptr::null_mut::<c_void>(); FRAMES + SKIP];
	// SAFETY: `raw` has room for the requested number of frames.
	let depth = unsafe { libc::backtrace(raw.as_mut_ptr(), (FRAMES + SKIP) as i32) }.max(0) as usize;
	if depth <= SKIP {
		return;
	}
	let mut frames = [0usize; FRAMES];
	let kept = (depth - SKIP).min(FRAMES);
	for (dst, src) in frames.iter_mut().zip(&raw[SKIP..SKIP + kept]) {
		*dst = *src as usize;
	}
	let Some(site) = site_for(&frames[..kept]) else {
		DROPPED.fetch_add(1, Relaxed);
		SITES_FULL.fetch_add(1, Relaxed);
		return;
	};
	let mut index = slot_home(ptr);
	for _ in 0..PROBE {
		let current = SLOT_PTR[index].load(Relaxed);
		if (current == EMPTY || current == TOMBSTONE)
			&& SLOT_PTR[index]
				.compare_exchange(current, ptr, Acquire, Relaxed)
				.is_ok()
		{
			SLOT_SITE[index].store(site, Relaxed);
			SLOT_WEIGHT[index].store(weight, Relaxed);
			LIVE_SLOTS.fetch_add(1, Relaxed);
			let entry = &SITE_TABLE[site];
			entry.live.fetch_add(weight, Relaxed);
			entry.samples.fetch_add(1, Relaxed);
			entry.total.fetch_add(weight, Relaxed);
			return;
		}
		index = (index + 1) % SLOTS;
	}
	DROPPED.fetch_add(1, Relaxed);
}

/// Called by the counting allocator before a block is freed or reallocated.
pub(crate) fn on_free(ptr: *mut u8) {
	if LIVE_SLOTS.load(Relaxed) == 0 {
		return;
	}
	let ptr = ptr as usize;
	let mut index = slot_home(ptr);
	for _ in 0..PROBE {
		if SLOT_PTR[index].load(Relaxed) == ptr
			&& SLOT_PTR[index]
				.compare_exchange(ptr, TOMBSTONE, Acquire, Relaxed)
				.is_ok()
		{
			let site = SLOT_SITE[index].load(Relaxed);
			let weight = SLOT_WEIGHT[index].load(Relaxed);
			LIVE_SLOTS.fetch_sub(1, Relaxed);
			let entry = &SITE_TABLE[site];
			entry.live.fetch_sub(weight, Relaxed);
			entry.samples.fetch_sub(1, Relaxed);
			return;
		}
		index = (index + 1) % SLOTS;
	}
}

/// One allocation site in a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SiteReport {
	pub live_bytes: usize,
	pub samples:    usize,
	pub total:      usize,
	pub frames:     Vec<usize>,
}

/// Sampling state for a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SiteSnapshot {
	/// Sampling interval in bytes; `None` when sampling is off.
	pub interval:   Option<usize>,
	pub dropped:    usize,
	/// Of `dropped`, how many found the site table full.
	pub sites_full: usize,
	/// Largest estimated live bytes first.
	pub sites:      Vec<SiteReport>,
}

pub(crate) fn snapshot(limit: usize) -> SiteSnapshot {
	let mut sites = Vec::new();
	for site in &SITE_TABLE {
		let hash = site.hash.load(Acquire);
		if hash == 0 || hash == PENDING {
			continue;
		}
		let live_bytes = site.live.load(Relaxed);
		if live_bytes == 0 || live_bytes > usize::MAX / 2 {
			continue;
		}
		let frames = site
			.frames
			.iter()
			.map(|frame| frame.load(Relaxed))
			.take_while(|&frame| frame != 0)
			.collect();
		sites.push(SiteReport {
			live_bytes,
			samples: site.samples.load(Relaxed),
			total: site.total.load(Relaxed),
			frames,
		});
	}
	sites.sort_by(|a, b| b.live_bytes.cmp(&a.live_bytes));
	sites.truncate(limit);
	SiteSnapshot {
		interval: interval(),
		dropped: DROPPED.load(Relaxed),
		sites_full: SITES_FULL.load(Relaxed),
		sites,
	}
}

/// Writes every live site, with all its frames, to `$PON_ALLOC_SITES_FILE` (one
/// line per site: live bytes, samples, total bytes, then `module+0xoffset`
/// frames). Each report overwrites the file, so it holds the latest census.
pub(crate) fn dump_to_file() {
	let Some(path) = std::env::var_os("PON_ALLOC_SITES_FILE") else {
		return;
	};
	let snapshot = snapshot(usize::MAX);
	let mut text = String::new();
	for site in &snapshot.sites {
		let _ = std::fmt::Write::write_fmt(
			&mut text,
			format_args!("{} {} {}", site.live_bytes, site.samples, site.total),
		);
		for frame in &site.frames {
			text.push(' ');
			let described = describe_frame(*frame);
			text.push_str(described.split(' ').next().unwrap_or(""));
		}
		text.push('\n');
	}
	let _ = std::fs::write(path, text);
}

/// `module+0xoffset` for a return address, so `addr2line -e <module>` can
/// resolve it. Falls back to the bare address.
pub(crate) fn describe_frame(frame: usize) -> String {
	// SAFETY: `Dl_info` is plain data, so the all-zero value is valid.
	let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
	// SAFETY: `dladdr` only reads the address and fills `info`.
	let found = unsafe { libc::dladdr(frame as *const c_void, &mut info) };
	if found == 0 || info.dli_fname.is_null() {
		return format!("{frame:#x}");
	}
	// SAFETY: `dli_fname` is a valid C string when `dladdr` succeeds.
	let name = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_string_lossy();
	let module = name.rsplit('/').next().unwrap_or(&name).to_string();
	let offset = frame.wrapping_sub(info.dli_fbase as usize);
	if info.dli_sname.is_null() {
		return format!("{module}+{offset:#x}");
	}
	// SAFETY: `dli_sname` is a valid C string when it is non-null.
	let symbol = unsafe { std::ffi::CStr::from_ptr(info.dli_sname) }.to_string_lossy();
	format!("{module}+{offset:#x} {symbol}")
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Whether `ptr` is currently tracked as a sampled block.
	fn is_tracked(ptr: usize) -> bool {
		SLOT_PTR.iter().any(|slot| slot.load(Relaxed) == ptr)
	}

	#[test]
	fn credit_pays_out_once_per_interval_with_the_crossed_weight() {
		// A private counter: the global one is shared with every other test thread.
		let credit = AtomicUsize::new(0);
		assert_eq!(take_credit(&credit, 100, 1000), None);
		assert_eq!(take_credit(&credit, 899, 1000), None);
		assert_eq!(take_credit(&credit, 1, 1000), Some(1000));
		assert_eq!(credit.load(Relaxed), 0);
		// A block larger than the interval earns every interval it spans.
		assert_eq!(take_credit(&credit, 3500, 1000), Some(3000));
		assert_eq!(credit.load(Relaxed), 500);
	}

	#[test]
	fn a_sampled_block_is_attributed_and_released_on_free() {
		// Other tests allocate concurrently, so look this pointer up by value instead
		// of comparing the global live-slot count.
		let ptr = 0x7f00_dead_0000usize;
		record(ptr, 4096);
		assert!(is_tracked(ptr));
		let report = snapshot(SITES);
		let site = report
			.sites
			.iter()
			.find(|site| site.live_bytes >= 4096)
			.expect("the sampled block shows up in its site");
		assert!(!site.frames.is_empty());
		on_free(ptr as *mut u8);
		assert!(!is_tracked(ptr));
	}

	#[test]
	fn freeing_an_unsampled_pointer_changes_nothing() {
		let ptr = 0x1234_5670usize;
		assert!(!is_tracked(ptr));
		on_free(ptr as *mut u8);
		assert!(!is_tracked(ptr));
	}
}
