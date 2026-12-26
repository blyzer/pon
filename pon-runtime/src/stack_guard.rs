//! Native-stack overflow guard.
//!
//! `sys.getrecursionlimit()` bounds compiled Python calls, but the runtime also
//! recurses through itself: the repr of a nested list, the comparison of nested
//! tuples, a chain of `map` objects. Overflowing the stack aborts the process,
//! so every such cycle passes through [`native_stack_exhausted`], which raises
//! a catchable `RecursionError` while there is still room to handle it.
//!
//! The check compares the stack pointer with the bounds of the current
//! thread's stack. It costs a thread-local load and a comparison.

use std::cell::Cell;

/// Room kept free for whatever runs below the last check: a collection, an
/// `exec` of a small module, building the exception, a signal frame. Debug
/// frames are several times larger.
const MARGIN: usize = if cfg!(debug_assertions) {
	512 << 10
} else {
	256 << 10
};

/// Extra room for running a module body, which parses and compiles source
/// before the next check is reached.
const COMPILE_MARGIN: usize = 2 * MARGIN;

/// Used when the bounds of the stack are unknown.
const FALLBACK_SIZE: usize = 1 << 20;

/// Stacks are treated as no larger than this, so that runaway recursion ends
/// even under `ulimit -s unlimited`.
const MAX_SIZE: usize = 256 << 20;

#[derive(Clone, Copy)]
struct Bounds {
	low:  usize,
	size: usize,
}

thread_local! {
	 static BOUNDS: Cell<Bounds> = const { Cell::new(Bounds { low: 0, size: 0 }) };
}

#[inline(always)]
fn stack_pointer() -> usize {
	let marker = 0u8;
	core::hint::black_box(&raw const marker) as usize
}

#[inline]
fn low_by(margin: usize) -> bool {
	let mut bounds = BOUNDS.get();
	if bounds.size == 0 {
		bounds = init_bounds();
	}
	// A small foreign stack still gets three quarters of its size.
	let margin = margin.min(bounds.size / 4);
	// The subtraction wraps when running on some other stack (a C extension
	// switching stacks), which then never counts as low.
	stack_pointer().wrapping_sub(bounds.low) < margin
}

#[cold]
#[inline(never)]
fn init_bounds() -> Bounds {
	let here = stack_pointer();
	let bounds = platform_bounds()
		.filter(|&(low, top)| low < here && here <= top)
		.map(|(low, top)| {
			let size = (top - low).min(MAX_SIZE);
			Bounds { low: top - size, size }
		})
		.filter(|bounds| bounds.low < here)
		.unwrap_or(Bounds { low: here.saturating_sub(FALLBACK_SIZE), size: FALLBACK_SIZE });
	BOUNDS.set(bounds);
	bounds
}

/// Forgets the cached bounds, after `setrlimit(RLIMIT_STACK)` moved them.
pub(crate) fn reset_bounds() {
	BOUNDS.set(Bounds { low: 0, size: 0 });
}

/// Lowest usable address and top of the current thread's stack.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn platform_bounds() -> Option<(usize, usize)> {
	// SAFETY: plain libc queries on the current thread; `attr` is initialized by
	// `pthread_getattr_np` before use and destroyed once.
	unsafe {
		let mut attr = core::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
		if libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()) != 0 {
			return None;
		}
		let mut attr = attr.assume_init();
		let mut low = core::ptr::null_mut();
		let mut size = 0;
		let mut guard = 0;
		let found = libc::pthread_attr_getstack(&attr, &mut low, &mut size) == 0
			&& libc::pthread_attr_getguardsize(&attr, &mut guard) == 0;
		libc::pthread_attr_destroy(&mut attr);
		if !found {
			return None;
		}
		let top = low as usize + size;
		// musl reports only the pages mapped so far for the main thread; the
		// stack can grow down to the resource limit.
		if cfg!(target_env = "musl") && libc::getpid() == libc::gettid() {
			let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
			if libc::getrlimit(libc::RLIMIT_STACK, &mut limit) != 0 {
				return None;
			}
			let size = usize::try_from(limit.rlim_cur)
				.unwrap_or(usize::MAX)
				.min(MAX_SIZE);
			return Some((top.saturating_sub(size), top));
		}
		Some((low as usize + guard, top))
	}
}

#[cfg(target_vendor = "apple")]
fn platform_bounds() -> Option<(usize, usize)> {
	// SAFETY: plain libc queries on the current thread.
	unsafe {
		let thread = libc::pthread_self();
		let top = libc::pthread_get_stackaddr_np(thread) as usize;
		let size = libc::pthread_get_stacksize_np(thread);
		(size != 0).then(|| (top.saturating_sub(size), top))
	}
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn platform_bounds() -> Option<(usize, usize)> {
	None
}

/// Whether native code must stop recursing. Raises nothing.
#[inline]
pub(crate) fn stack_low() -> bool {
	low_by(MARGIN)
}

/// Whether optional work that needs stack, such as an automatic collection,
/// should wait until the stack is shallower.
#[inline]
pub(crate) fn stack_too_low_for_collection() -> bool {
	low_by(MARGIN + MARGIN / 2)
}

/// Message for a `RecursionError`; `activity` is CPython's `where` text, such
/// as `" in comparison"`.
pub(crate) fn overflow_message(activity: &str) -> String {
	let bounds = BOUNDS.get();
	let used = bounds
		.low
		.wrapping_add(bounds.size)
		.wrapping_sub(stack_pointer());
	format!("Stack overflow (used {} kB){activity}", used >> 10)
}

/// Returns `true` with a `RecursionError` pending when the native stack is
/// nearly used up; the caller must then return its error value. Must not be
/// called while holding the runtime lock, which raising takes.
#[inline]
pub(crate) fn native_stack_exhausted(activity: &str) -> bool {
	if !stack_low() {
		return false;
	}
	raise_overflow(activity);
	true
}

/// [`native_stack_exhausted`] for callers about to compile and run a module.
#[inline]
pub(crate) fn native_stack_exhausted_for_compile(activity: &str) -> bool {
	if !low_by(COMPILE_MARGIN) {
		return false;
	}
	raise_overflow(activity);
	true
}

/// [`native_stack_exhausted`] for helpers that return `Result<_, String>`. The
/// pending exception is authoritative; the text only feeds diagnostics.
#[inline]
pub(crate) fn check_native_stack(activity: &str) -> Result<(), String> {
	if native_stack_exhausted(activity) {
		return Err("native stack exhausted".to_owned());
	}
	Ok(())
}

#[cold]
#[inline(never)]
fn raise_overflow(activity: &str) {
	crate::abi::exc::raise_kind_error_text(
		crate::types::exc::ExceptionKind::RecursionError,
		&overflow_message(activity),
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	fn recurse(depth: usize) -> usize {
		let frame = core::hint::black_box([0u8; 1024]);
		if stack_low() {
			return depth;
		}
		recurse(depth + 1) + usize::from(frame[0])
	}

	#[test]
	fn runaway_recursion_stops_on_threads_of_any_size() {
		for size in [1 << 20, 2 << 20, 16 << 20] {
			let depth = std::thread::Builder::new()
				.stack_size(size)
				.spawn(|| recurse(0))
				.expect("thread should start")
				.join()
				.expect("recursion should stop before the stack ends");
			// Most of the stack must stay usable.
			assert!(depth * 1024 > size / 4, "stopped after {depth} frames of a {size} byte stack");
		}
	}

	#[test]
	fn a_shallow_stack_is_not_low() {
		std::thread::spawn(|| {
			assert!(!stack_low());
			let bounds = BOUNDS.get();
			assert!((bounds.low..bounds.low + bounds.size).contains(&stack_pointer()));
			reset_bounds();
			assert!(!stack_low());
		})
		.join()
		.expect("thread should finish");
	}
}
