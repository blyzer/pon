//! Synchronization primitives for the no-GIL runtime.
//!
//! This module owns object/type critical sections, generated-code write-barrier
//! shims, and the blocking-region/safepoint contract used by the GC handshake.

use core::{
	ops::{Deref, DerefMut},
	ptr,
	sync::atomic::{AtomicUsize, Ordering},
};
use std::cell::RefCell;
use std::{
	collections::HashMap,
	sync::{LazyLock, LockResult, Mutex, MutexGuard, TryLockError, TryLockResult},
};

use crate::{
	object::{PyObject, PyType},
	thread_state::thread_state_lock,
};

/// Runtime mutex used for state shared across Python threads.
///
/// `PonMutex` is a thin documented wrapper around [`std::sync::Mutex`].
/// Poisoning is preserved: callers see the same [`LockResult`] and
/// [`TryLockResult`] contract as the standard library.
#[derive(Debug, Default)]
pub struct PonMutex<T: ?Sized> {
	inner: Mutex<T>,
}

impl<T> PonMutex<T> {
	/// Creates a new runtime mutex containing `value`.
	#[must_use]
	pub const fn new(value: T) -> Self {
		Self { inner: Mutex::new(value) }
	}

	/// Consumes the mutex and returns the protected value.
	///
	/// Poisoning is reported exactly as it is by [`Mutex::into_inner`].
	pub fn into_inner(self) -> LockResult<T> {
		self.inner.into_inner()
	}
}

impl<T: ?Sized> PonMutex<T> {
	/// Locks the mutex, blocking the current thread until it can be acquired.
	///
	pub fn lock(&self) -> LockResult<PonMutexGuard<'_, T>> {
		self
			.inner
			.lock()
			.map(PonMutexGuard::new)
			.map_err(|poison| std::sync::PoisonError::new(PonMutexGuard::new(poison.into_inner())))
	}

	/// Attempts to lock the mutex without blocking.
	pub fn try_lock(&self) -> TryLockResult<PonMutexGuard<'_, T>> {
		self
			.inner
			.try_lock()
			.map(PonMutexGuard::new)
			.map_err(|err| match err {
				TryLockError::Poisoned(poison) => TryLockError::Poisoned(std::sync::PoisonError::new(
					PonMutexGuard::new(poison.into_inner()),
				)),
				TryLockError::WouldBlock => TryLockError::WouldBlock,
			})
	}

	/// Returns a mutable reference to the protected value.
	///
	/// This requires exclusive access to the mutex object and therefore cannot
	/// race with any lock holder.
	pub fn get_mut(&mut self) -> LockResult<&mut T> {
		self.inner.get_mut()
	}
}

/// Guard returned by [`PonMutex::lock`] and [`PonMutex::try_lock`].
///
/// Dropping the guard releases the mutex.  The wrapper keeps the public runtime
/// API independent from the concrete standard-library guard type while still
/// dereferencing to the protected value.
#[derive(Debug)]
pub struct PonMutexGuard<'a, T: ?Sized> {
	inner: MutexGuard<'a, T>,
}

impl<'a, T: ?Sized> PonMutexGuard<'a, T> {
	fn new(inner: MutexGuard<'a, T>) -> Self {
		Self { inner }
	}
}

impl<T: ?Sized> Deref for PonMutexGuard<'_, T> {
	type Target = T;

	fn deref(&self) -> &Self::Target {
		&self.inner
	}
}

impl<T: ?Sized> DerefMut for PonMutexGuard<'_, T> {
	fn deref_mut(&mut self) -> &mut Self::Target {
		&mut self.inner
	}
}

/// Side-table entry for no-GIL type coordination.
///
/// This intentionally lives outside [`PyType`] so enabling future type-level
/// locks or version epochs cannot shift object/type payload offsets.
#[derive(Debug)]
struct TypeThreadingMeta {
	lock:          PonMutex<()>,
	version_epoch: AtomicUsize,
}

impl TypeThreadingMeta {
	fn new() -> Self {
		Self { lock: PonMutex::new(()), version_epoch: AtomicUsize::new(0) }
	}
}

static TYPE_THREADING_META: LazyLock<Mutex<HashMap<usize, &'static TypeThreadingMeta>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

fn type_threading_meta(ty: *const PyType) -> &'static TypeThreadingMeta {
	let key = ty as usize;
	let mut table = TYPE_THREADING_META
		.lock()
		.expect("type threading side table should not be poisoned");

	*table
		.entry(key)
		.or_insert_with(|| Box::leak(Box::new(TypeThreadingMeta::new())))
}

/// Locks side-table metadata for `ty` without adding fields to [`PyType`].
///
/// The metadata is created lazily and remains off-object, preserving the object
/// layout while giving mutation paths a stable type-level mutex accessor.
pub fn lock_type(ty: *const PyType) -> LockResult<PonMutexGuard<'static, ()>> {
	type_threading_meta(ty).lock.lock()
}

/// Returns the side-table type version epoch for `ty`.
#[must_use]
pub fn type_version_epoch(ty: *const PyType) -> usize {
	type_threading_meta(ty)
		.version_epoch
		.load(Ordering::Acquire)
}

/// Bumps and returns the side-table type version epoch for `ty`.
pub fn bump_type_version_epoch(ty: *const PyType) -> usize {
	type_threading_meta(ty)
		.version_epoch
		.fetch_add(1, Ordering::AcqRel)
		+ 1
}
// ─── J0.3 §6 note A: subclass registry for transitive IC invalidation ────────
//
// An `AttrIC` guards only the receiver type's version tag, but attribute
// lookup traverses the MRO: mutating `Base.attr` changes lookups on `Derived`
// instances whose caches guard `Derived.version_tag`.  Every published type
// therefore registers with its direct bases at class-creation time, and
// [`type_modified`] bumps the mutated type plus all transitive descendants.
//
// The table holds weak addresses.  Types are currently immortal (leaked
// boxes/statics); if type reclamation ever lands, the collector must clear
// dead entries (J0.3 §3.1 identity-lifetime contract).
static TYPE_SUBCLASSES: LazyLock<Mutex<HashMap<usize, Vec<usize>>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// Records `derived` as a direct subclass of `base` for transitive
/// version-tag invalidation.  Called by class creation once per direct base;
/// self-registration is ignored.
pub fn register_subclass(base: *const PyType, derived: *const PyType) {
	if base.is_null() || derived.is_null() || core::ptr::eq(base, derived) {
		return;
	}
	let mut table = TYPE_SUBCLASSES
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	let children = table.entry(base as usize).or_default();
	if !children.contains(&(derived as usize)) {
		children.push(derived as usize);
	}
}

/// Direct (declared-base) subclass registry backing `cls.__subclasses__()`.
/// Distinct from [`TYPE_SUBCLASSES`], which records every MRO ancestor for
/// transitive IC invalidation.
static TYPE_DIRECT_SUBCLASSES: LazyLock<Mutex<HashMap<usize, Vec<usize>>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// Records `derived` as a declared direct subclass of `base`.
pub fn register_direct_subclass(base: *const PyType, derived: *const PyType) {
	if base.is_null() || derived.is_null() || core::ptr::eq(base, derived) {
		return;
	}
	let mut table = TYPE_DIRECT_SUBCLASSES
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	let children = table.entry(base as usize).or_default();
	if !children.contains(&(derived as usize)) {
		children.push(derived as usize);
	}
}

/// Declared direct subclasses of `base` in registration order.
#[must_use]
pub fn direct_subclasses(base: *const PyType) -> Vec<*mut PyType> {
	let table = TYPE_DIRECT_SUBCLASSES
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	table
		.get(&(base as usize))
		.map(|children| {
			children
				.iter()
				.map(|&address| address as *mut PyType)
				.collect()
		})
		.unwrap_or_default()
}

// ─── GC rooting registry for types that own a namespace dictionary ──────────
//
// Type objects are malloc'd (`Box::into_raw`) rather than GC-heap allocations,
// so the collector cannot trace through a type to the GC-managed values stored
// in its `tp_dict` (`PyClassDict`).  Every type that acquires a namespace
// registers here, and `abi::collect` roots each registered type's dict values
// on every collection.  Like the subclass tables above, entries rely on the
// current immortal-types contract (leaked boxes/statics); if type reclamation
// ever lands, the collector must clear dead entries.
static TYPES_WITH_NAMESPACE: LazyLock<Mutex<Vec<usize>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Records `ty` as owning a `PyClassDict` namespace whose values must be
/// treated as GC roots.  Idempotent; NULL is ignored.
pub fn register_namespaced_type(ty: *const PyType) {
	if ty.is_null() {
		return;
	}
	let mut table = TYPES_WITH_NAMESPACE
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	if !table.contains(&(ty as usize)) {
		table.push(ty as usize);
	}
}

/// Snapshot of every namespace-owning type in registration order.
#[must_use]
pub fn namespaced_types() -> Vec<*mut PyType> {
	let table = TYPES_WITH_NAMESPACE
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	table
		.iter()
		.map(|&address| address as *mut PyType)
		.collect()
}

/// Post-publication type mutation hook (J0.3 §6): bumps the in-object
/// `version_tag` of `ty` and every transitive subclass, plus each type's
/// side-table `version_epoch` (the ordered FT counter, step 4 of the §7
/// mutation discipline).
///
/// Callers own mutation atomicity: invoke this AFTER the type-dict/slot write,
/// on the mutating thread (single-threaded today; under the type critical
/// section).
pub fn type_modified(ty: *const PyType) {
	if ty.is_null() {
		return;
	}
	let mut pending = vec![ty as usize];
	let mut seen: Vec<usize> = Vec::new();
	let table = TYPE_SUBCLASSES
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	while let Some(address) = pending.pop() {
		if seen.contains(&address) {
			continue;
		}
		seen.push(address);
		if let Some(children) = table.get(&address) {
			pending.extend(children.iter().copied());
		}
	}
	drop(table);
	for address in seen {
		let ty = address as *const PyType;
		// SAFETY: Registered types are immortal for the process lifetime; the
		// registry only ever holds addresses of published `PyType` objects.
		unsafe { (*ty).bump_version() };
		bump_type_version_epoch(ty);
	}
}

/// The callee-saved registers of a thread that stops for collections.
///
/// The collector scans a stopped thread's stack, but a pointer can live in one
/// of these registers only. Whichever native function saves it next may do so
/// outside the scanned range, so the registers are published with the stack.
#[cfg(target_arch = "x86_64")]
pub(crate) type SavedRegisters = [usize; 6];
#[cfg(target_arch = "aarch64")]
pub(crate) type SavedRegisters = [usize; 10];

/// Body of a naked `extern "C" fn()`: calls `$target` with a pointer to a
/// [`SavedRegisters`] block on the stack.
macro_rules! save_registers_and_call {
	($target:path) => {{
		#[cfg(target_arch = "x86_64")]
		core::arch::naked_asm!(
			"push rbp",
			"push rbx",
			"push r12",
			"push r13",
			"push r14",
			"push r15",
			"mov rdi, rsp",
			"sub rsp, 8",
			"call {target}",
			"add rsp, 56",
			"ret",
			target = sym $target,
		);
		#[cfg(target_arch = "aarch64")]
		core::arch::naked_asm!(
			"stp x29, x30, [sp, #-96]!",
			"stp x19, x20, [sp, #16]",
			"stp x21, x22, [sp, #32]",
			"stp x23, x24, [sp, #48]",
			"stp x25, x26, [sp, #64]",
			"stp x27, x28, [sp, #80]",
			"add x0, sp, #16",
			"bl {target}",
			"ldp x29, x30, [sp], #96",
			"ret",
			target = sym $target,
		);
	}};
}

/// Marks the current thread as parked in a GC-safe blocking region.
///
/// Call this immediately before a native wait that may block without executing
/// generated-code safepoints (poll/select, condition-variable waits, sleeps,
/// joins, blocking syscalls).  The function publishes a stack pointer inside
/// the caller's frame and increments a nesting counter in the current
/// `PonThreadState`.  While the counter is non-zero, a collector treats the
/// thread as stopped and scans the published `[stack_top_fp, stack_base]` span.
///
/// The thread gives up its critical sections until it leaves the region, so a
/// thread that waits for one of them is never held up by this one.
///
/// A naked shim: only at its first instruction do the callee-saved registers
/// still hold the caller's values. See [`SavedRegisters`].
#[unsafe(naked)]
pub extern "C" fn enter_blocking_region() {
	save_registers_and_call!(publish_blocking_region)
}

unsafe extern "C" fn publish_blocking_region(registers: *const SavedRegisters) {
	let released = release_critical_sections();
	RELEASED_SECTIONS.with(|stack| stack.borrow_mut().push(released));
	// SAFETY: The shim passes a live register block.
	unsafe { publish_stopped(registers) };
}

/// Leaves a blocking region previously entered by this thread.
///
/// The call is nesting-safe.  If a collector requested a stop while the native
/// wait was finishing, this function immediately runs the safepoint slow path
/// before returning to Python execution. It leaves pending signals to the next
/// poll, because it could not report that a handler raised, and it keeps the
/// `errno` of the system call.
pub fn leave_blocking_region() -> Result<(), &'static str> {
	#[cfg(not(target_os = "macos"))]
	use libc::__errno_location as errno_location;
	#[cfg(target_os = "macos")]
	use libc::__error as errno_location;

	// SAFETY: `errno_location` returns this thread's live errno slot.
	let errno = unsafe { *errno_location() };
	let result = leave_stopped_state();
	if result.is_ok() {
		let released = RELEASED_SECTIONS.with(|stack| stack.borrow_mut().pop());
		reacquire_critical_sections(released.unwrap_or_default());
	}
	// SAFETY: As above.
	unsafe { *errno_location() = errno };
	result
}

/// Publishes this thread as stopped, without giving up critical sections.
#[unsafe(naked)]
extern "C" fn enter_stopped_state() {
	save_registers_and_call!(publish_stopped)
}

unsafe extern "C" fn publish_stopped(registers: *const SavedRegisters) {
	// SAFETY: The shims pass a live register block.
	let saved = unsafe { *registers };
	thread_state_lock().enter_gc_safe_region(registers.cast::<u8>().cast_mut(), saved);
}

/// Makes this thread count as running again, once no collection is under way.
///
/// Checking for a stop request and leaving are one step under the state lock.
/// A collector that already counted this thread as stopped would otherwise find
/// it running, skip its stack, and free what only that refers to.
fn leave_stopped_state() -> Result<(), &'static str> {
	loop {
		{
			let mut state = thread_state_lock();
			if !must_stop_for_collection() {
				return state.leave_gc_safe_region();
			}
		}
		pon_gc::ack_global_stop();
		pon_gc::wait_for_global_resume();
	}
}

fn must_stop_for_collection() -> bool {
	pon_gc::gc_stop_requested() && !pon_gc::current_thread_is_collecting()
}

/// Runs `op`, which may block and must not touch Python objects, in a blocking
/// region.
pub(crate) fn blocking<T>(op: impl FnOnce() -> T) -> T {
	let _region = BlockingRegionGuard::enter();
	op()
}

/// Runs `op` with this thread's critical sections given up.
///
/// For Python code called from inside one, such as an `__eq__` during a lookup:
/// it can wait for a thread that needs the same section. The caller must check
/// its object again afterwards.
pub(crate) fn without_critical_sections<T>(op: impl FnOnce() -> T) -> T {
	struct Reacquire(ReleasedSections);
	impl Drop for Reacquire {
		fn drop(&mut self) {
			reacquire_critical_sections(core::mem::take(&mut self.0));
		}
	}
	let _reacquire = Reacquire(release_critical_sections());
	op()
}

/// The compiler holds this for reading while it works, which takes long and
/// passes no safepoint. A fork takes it for writing: the child has only the
/// forking thread, and could not use what another left half done.
static COMPILING: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Set while a fork waits for the compilers. The background one often has work
/// left, and would otherwise hardly leave a gap.
static FORK_WAITS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

const COMPILER_POLL: core::time::Duration = core::time::Duration::from_micros(50);

/// Marks this thread as compiling. The guard must not be held while Python code
/// runs, while this thread stops for a collection, or by a thread that calls
/// this again.
pub fn compiling() -> impl Drop {
	use std::sync::TryLockError;
	loop {
		if !FORK_WAITS.load(Ordering::Acquire) {
			match COMPILING.try_read() {
				Ok(guard) => return guard,
				Err(TryLockError::Poisoned(poison)) => return poison.into_inner(),
				Err(TryLockError::WouldBlock) => {},
			}
		}
		// Another thread forks, and waits for this one to stop if it is
		// attached. A blocking region would attach it for good.
		let pause = || std::thread::sleep(COMPILER_POLL);
		if crate::thread::current_thread_is_attached() {
			blocking(pause);
		} else {
			pause();
		}
	}
}

/// Waits for compilations to end, and keeps new ones from starting. They do not
/// wait for other threads, so this ends.
pub(crate) fn block_compiling() -> impl Drop {
	use std::sync::TryLockError;
	FORK_WAITS.store(true, Ordering::Release);
	let guard = loop {
		match COMPILING.try_write() {
			Ok(guard) => break guard,
			Err(TryLockError::Poisoned(poison)) => break poison.into_inner(),
			Err(TryLockError::WouldBlock) => std::thread::sleep(COMPILER_POLL),
		}
	};
	FORK_WAITS.store(false, Ordering::Release);
	guard
}

/// Threads that wait for a change of something behind a mutex.
///
/// Unlike with `Condvar`, a thread takes the mutex again only once it counts as
/// running. A thread that counts as stopped must not hold one, not even
/// briefly: it would stay locked in a child that is forked meanwhile.
#[derive(Default)]
pub(crate) struct WaitQueue(std::sync::Mutex<std::collections::VecDeque<std::sync::Arc<Waiter>>>);

struct Waiter {
	thread:  std::thread::Thread,
	process: u32,
	since:   std::time::Instant,
	/// Only changes while the waiter is in the queue, with the queue locked.
	state:   core::sync::atomic::AtomicU8,
}

const WAITING: u8 = 0;
const WOKEN: u8 = 1;
const CHOSEN: u8 = 2;

impl Waiter {
	fn wake(&self, state: u8) {
		self.state.store(state, Ordering::Release);
		self.thread.unpark();
	}
}

impl WaitQueue {
	pub(crate) const fn new() -> Self {
		Self(std::sync::Mutex::new(std::collections::VecDeque::new()))
	}

	fn waiters(
		&self,
	) -> std::sync::MutexGuard<'_, std::collections::VecDeque<std::sync::Arc<Waiter>>> {
		self.0.lock().unwrap_or_else(|poison| poison.into_inner())
	}

	/// Releases `guard` and waits in a blocking region until notified, for
	/// `timeout` at most, or until `interrupted`, which it asks from time to
	/// time. Goes first if this thread has waited `since` then: another one was
	/// faster to use what it had been notified of.
	///
	/// Returns whether [`Self::wake_first`] keeps something for this thread.
	pub(crate) fn wait<T>(
		&self,
		guard: std::sync::MutexGuard<'_, T>,
		timeout: Option<core::time::Duration>,
		since: Option<std::time::Instant>,
		interrupted: Option<fn() -> bool>,
	) -> bool {
		const INTERVAL: core::time::Duration = core::time::Duration::from_millis(50);
		let waiter = std::sync::Arc::new(Waiter {
			thread:  std::thread::current(),
			process: std::process::id(),
			since:   since.unwrap_or_else(std::time::Instant::now),
			state:   core::sync::atomic::AtomicU8::new(WAITING),
		});
		if since.is_some() {
			self.waiters().push_front(std::sync::Arc::clone(&waiter));
		} else {
			self.waiters().push_back(std::sync::Arc::clone(&waiter));
		}
		drop(guard);
		let deadline = timeout.map(|timeout| std::time::Instant::now() + timeout);
		let woken = blocking(|| {
			loop {
				if waiter.state.load(Ordering::Acquire) != WAITING {
					return true;
				}
				let left = deadline
					.map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()));
				if left.is_some_and(|left| left.is_zero())
					|| interrupted.is_some_and(|interrupted| interrupted())
				{
					return false;
				}
				let interval = interrupted.map(|_| INTERVAL);
				match left.into_iter().chain(interval).min() {
					Some(time) => std::thread::park_timeout(time),
					None => std::thread::park(),
				}
			}
		});
		if !woken {
			self
				.waiters()
				.retain(|other| !std::sync::Arc::ptr_eq(other, &waiter));
		}
		waiter.state.load(Ordering::Acquire) == CHOSEN
	}

	pub(crate) fn notify_one(&self) {
		self.notify(1);
	}

	/// Wakes the first thread. Returns whether it has waited so long that the
	/// caller must keep what it gives up for it. Without that, a thread that
	/// takes a lock again at once can win every time. `CPython` does the same
	/// after 1 ms.
	pub(crate) fn wake_first(&self) -> bool {
		const FAIR_AFTER: core::time::Duration = core::time::Duration::from_millis(1);
		let mut waiters = self.waiters();
		while let Some(waiter) = waiters.pop_front() {
			if waiter.process == std::process::id() {
				let late = waiter.since.elapsed() >= FAIR_AFTER;
				waiter.wake(if late { CHOSEN } else { WOKEN });
				return late;
			}
		}
		false
	}

	pub(crate) fn notify_all(&self) {
		self.notify(usize::MAX);
	}

	fn notify(&self, mut count: usize) {
		let mut waiters = self.waiters();
		while count > 0
			&& let Some(waiter) = waiters.pop_front()
		{
			// A forked child has the entries of its parent's threads.
			if waiter.process == std::process::id() {
				waiter.wake(WOKEN);
				count -= 1;
			}
		}
	}
}

/// Keeps a free lock for the thread that [`WaitQueue::wake_first`] chose: 0, or
/// the process of that thread. A forked child does not have it.
#[derive(Default)]
pub(crate) struct Reservation(u32);

impl Reservation {
	pub(crate) fn is_active(&self) -> bool {
		self.0 != 0 && self.0 == std::process::id()
	}

	/// Whether this thread must leave the lock to the chosen one. A finalizer
	/// must not: the chosen thread waits for the end of the collection.
	pub(crate) fn excludes_this_thread(&self) -> bool {
		self.is_active() && !pon_gc::current_thread_is_collecting()
	}

	/// Wakes a thread for the lock, unless a chosen one is on its way.
	pub(crate) fn offer(&mut self, queue: &WaitQueue) {
		if !self.is_active() {
			self.0 = if queue.wake_first() {
				std::process::id()
			} else {
				0
			};
		}
	}

	/// For the chosen thread, which now takes the lock or waits again.
	pub(crate) fn end(&mut self) {
		self.0 = 0;
	}
}

/// Waits on `queue`, for `timeout` at most. Returns whether
/// [`WaitQueue::wake_first`] keeps something for this thread. If not, runs
/// `after` with `mutex` locked again.
///
/// Fails if a Python signal handler raised, with its exception pending. Only
/// the main thread runs handlers, so only it wakes up regularly to look for
/// signals. For `since`, see [`WaitQueue::wait`].
pub(crate) fn wait_interruptibly<T>(
	queue: &WaitQueue,
	mutex: &std::sync::Mutex<T>,
	guard: std::sync::MutexGuard<'_, T>,
	timeout: Option<core::time::Duration>,
	since: Option<std::time::Instant>,
	after: impl FnOnce(&mut T),
) -> Result<bool, ()> {
	let interrupted = crate::native::signal::running_on_main_thread()
		.then_some(crate::native::signal::has_pending_signals as fn() -> bool);
	if queue.wait(guard, timeout, since, interrupted) {
		return Ok(true);
	}
	after(&mut mutex.lock().unwrap_or_else(|poison| poison.into_inner()));
	// Not with the mutex locked: this can park the thread for a collection.
	if safepoint_poll() == 0 {
		Ok(false)
	} else {
		Err(())
	}
}

/// RAII helper for native waits with a lexical blocking scope.
#[must_use]
pub struct BlockingRegionGuard {
	active: bool,
}

impl BlockingRegionGuard {
	/// Enters a blocking region and returns a guard that leaves on drop.
	pub fn enter() -> Self {
		enter_blocking_region();
		Self { active: true }
	}

	/// Leaves now and reports unmatched-leave errors to the caller.
	pub fn leave(&mut self) -> Result<(), &'static str> {
		if !self.active {
			return Ok(());
		}
		self.active = false;
		leave_blocking_region()
	}
}

impl Drop for BlockingRegionGuard {
	fn drop(&mut self) {
		let _ = self.leave();
	}
}

/// Generated-code safepoint body shared by JIT and AoT.
///
/// Returns `0` when execution may continue and `-1` when a pending Python
/// signal handler raised an exception.  The GC handshake is still honored before
/// returning a signal error so collectors are never left waiting on a mutator
/// that happened to notice a signal first.
pub fn safepoint_poll() -> i32 {
	let mut status = 0;
	if crate::native::signal::has_pending_signals()
		&& unsafe { crate::native::signal::process_pending_signals() }.is_err()
	{
		status = -1;
	}
	park_for_collection();
	status
}

/// Waits here while another thread that has asked for a stop collects garbage.
/// Critical sections are given up meanwhile, see [`release_critical_sections`].
pub(crate) fn park_for_collection() {
	if !must_stop_for_collection() {
		return;
	}
	let released = release_critical_sections();
	enter_stopped_state();
	let left = leave_stopped_state();
	debug_assert!(left.is_ok());
	reacquire_critical_sections(released);
}

/// AoT-visible generated-code safepoint helper.
#[unsafe(no_mangle)]
pub extern "C" fn pon_safepoint_poll() -> i32 {
	safepoint_poll()
}

/// Generated-code poll at a loop back-edge.
///
/// Also runs a due automatic collection. Calls do so too, but a loop such as
/// `for x in y: data += x` makes none, and its garbage piled up until it ended.
/// A call in the loop body could collect here with the same values live, so
/// this asks nothing new of the generated code.
#[unsafe(no_mangle)]
pub extern "C" fn pon_loop_poll() -> i32 {
	let status = safepoint_poll();
	if status == 0 {
		crate::abi::maybe_auto_collect();
	}
	status
}

const GLOBAL_CRITICAL_SECTION_KEY: usize = 0;

static GLOBAL_CRITICAL_SECTION_LOCK: PonMutex<()> = PonMutex::new(());

/// Number of object critical-section locks.  Objects share locks by address
/// hash instead of owning one each: the lock table is a fixed array, so it
/// neither grows with the number of objects ever locked nor leaks a mutex per
/// address.  Two objects that hash to the same stripe simply contend, and
/// nesting on both is treated as re-entry on that one lock.
const OBJECT_CRITICAL_SECTION_STRIPES: usize = 4096;

static OBJECT_CRITICAL_SECTION_LOCKS: [PonMutex<()>; OBJECT_CRITICAL_SECTION_STRIPES] =
	[const { PonMutex::new(()) }; OBJECT_CRITICAL_SECTION_STRIPES];

#[derive(Debug)]
struct HeldCriticalLock {
	key:   usize,
	owns:  bool,
	guard: Option<PonMutexGuard<'static, ()>>,
}

#[derive(Debug, Default)]
struct CriticalSectionFrame {
	/// The section's locks in key order. Inline, because every access to a list
	/// enters a section.
	locks:     [Option<HeldCriticalLock>; 2],
	/// Guards this frame released when it was entered, as `(frame index, key)`,
	/// sorted by key.  Naming the frame matters: a lock key can be owned by more
	/// than one frame at once (an inner section that suspended an outer one and
	/// then took the same key itself), and the guard must go back to the frame
	/// that held it, not to the outermost frame that owns the key.
	suspended: Vec<(usize, usize)>,
}

/// Critical-section locks a thread has given up, as `(frame index, key)`.
pub(crate) type ReleasedSections = Vec<(usize, usize)>;

thread_local! {
	 static CRITICAL_SECTION_STACK: RefCell<Vec<CriticalSectionFrame>> = const { RefCell::new(Vec::new()) };
	 /// What each active blocking region of this thread has given up.
	 static RELEASED_SECTIONS: RefCell<Vec<ReleasedSections>> = const { RefCell::new(Vec::new()) };
}

/// Gives up every critical section of this thread, to be taken back with
/// [`reacquire_critical_sections`].
///
/// A thread does this before it stops for a collection, blocks, or collects.
/// Waiting for a critical section does not let a collection proceed, because
/// the waiting code may hold unrooted values. So a stopped holder would keep
/// the waiting thread from stopping, and the collection would never start.
///
/// Code in a critical section must therefore expect other threads to change its
/// objects during any call that can run Python code or block.
pub(crate) fn release_critical_sections() -> ReleasedSections {
	CRITICAL_SECTION_STACK.with(|stack| {
		let mut stack = stack.borrow_mut();
		if stack.is_empty() {
			return Vec::new();
		}
		suspend_active_locks(&mut stack)
	})
}

/// Takes back what [`release_critical_sections`] gave up. The thread must count
/// as running: it owns the sections once this returns.
pub(crate) fn reacquire_critical_sections(released: ReleasedSections) {
	if !released.is_empty() {
		CRITICAL_SECTION_STACK
			.with(|stack| restore_suspended_locks(&mut stack.borrow_mut(), released));
	}
}

/// Guard for runtime object critical sections.
///
/// Locks striped mutexes selected by object address.  Nested
/// sections that would acquire a new mutex suspend
/// the current thread's active critical-section guards, acquire the requested
/// mutexes in deterministic address order, and restore the suspended guards
/// when the inner section ends.  This mirrors CPython-style suspend-on-reentry
/// while preserving the existing object layout.
#[derive(Debug)]
pub struct CriticalSectionGuard {
	active: bool,
}

impl CriticalSectionGuard {
	fn enter(object: *mut PyObject) -> Self {
		push_critical_section(section_keys(object));
		Self { active: true }
	}

	fn enter2(left: *mut PyObject, right: *mut PyObject) -> Self {
		push_critical_section(section_keys2(left, right));
		Self { active: true }
	}

	fn leave(&mut self) {
		if self.active {
			pop_critical_section();
			self.active = false;
		}
	}
}

impl Drop for CriticalSectionGuard {
	fn drop(&mut self) {
		self.leave();
	}
}

/// Identity of the lock that guards `object`: `1 + stripe`, so it never equals
/// [`GLOBAL_CRITICAL_SECTION_KEY`].  Callers sort and de-duplicate these keys,
/// so two objects on one stripe are locked once.
fn critical_section_key(object: *mut PyObject) -> usize {
	// Heap objects are 16-byte aligned; mix the bits so neighbours spread out.
	let hash = ((object as usize >> 4) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
	1 + ((hash >> 40) as usize % OBJECT_CRITICAL_SECTION_STRIPES)
}

/// Lock keys of one section, without duplicates and in the order to lock them.
type SectionKeys = [Option<usize>; 2];

fn section_keys(object: *mut PyObject) -> SectionKeys {
	[Some(critical_section_key(object)), None]
}

fn section_keys2(left: *mut PyObject, right: *mut PyObject) -> SectionKeys {
	let (left, right) = (critical_section_key(left), critical_section_key(right));
	[Some(left.min(right)), (left != right).then_some(left.max(right))]
}

fn critical_section_lock(key: usize) -> &'static PonMutex<()> {
	if key == GLOBAL_CRITICAL_SECTION_KEY {
		return &GLOBAL_CRITICAL_SECTION_LOCK;
	}

	&OBJECT_CRITICAL_SECTION_LOCKS[key - 1]
}

/// The mutex guards no data of its own, so a panic in a section says nothing
/// about it. Other objects share the lock and must stay usable.
fn lock_critical_section(key: usize) -> PonMutexGuard<'static, ()> {
	critical_section_lock(key)
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether this thread holds the lock for `key`.
fn lock_is_active(stack: &[CriticalSectionFrame], key: usize) -> bool {
	stack
		.iter()
		.flat_map(|frame| frame.locks.iter().flatten())
		.any(|lock| lock.key == key && lock.guard.is_some())
}

fn suspend_active_locks(stack: &mut [CriticalSectionFrame]) -> Vec<(usize, usize)> {
	let mut held = Vec::new();
	for (index, frame) in stack.iter_mut().enumerate() {
		for lock in frame.locks.iter_mut().flatten() {
			if lock.owns && lock.guard.is_some() {
				lock.guard.take();
				held.push((index, lock.key));
			}
		}
	}
	// Restore in key order so every thread takes locks in the same order.
	held.sort_unstable_by_key(|&(index, key)| (key, index));
	held
}

fn restore_suspended_locks(stack: &mut [CriticalSectionFrame], suspended: Vec<(usize, usize)>) {
	for (index, key) in suspended {
		let guard = lock_critical_section(key);
		let owner = stack.get_mut(index).and_then(|frame| {
			frame
				.locks
				.iter_mut()
				.flatten()
				.find(|lock| lock.key == key && lock.owns && lock.guard.is_none())
		});
		debug_assert!(owner.is_some(), "suspended critical-section lock had no owner");
		if let Some(owner) = owner {
			owner.guard = Some(guard);
		}
	}
}

fn push_critical_section(keys: SectionKeys) {
	CRITICAL_SECTION_STACK.with(|stack| {
		let mut stack = stack.borrow_mut();
		// With no lock left to take, the outer sections keep theirs.
		let owns = !keys
			.iter()
			.flatten()
			.all(|&key| lock_is_active(&stack, key));
		let suspended = if owns {
			suspend_active_locks(&mut stack)
		} else {
			Vec::new()
		};
		let locks = keys.map(|key| {
			key.map(|key| HeldCriticalLock {
				key,
				owns,
				guard: owns.then(|| lock_critical_section(key)),
			})
		});
		stack.push(CriticalSectionFrame { locks, suspended });
	});
}

fn pop_critical_section() {
	CRITICAL_SECTION_STACK.with(|stack| {
		let mut stack = stack.borrow_mut();
		let frame = stack
			.pop()
			.expect("critical-section end without matching begin");
		let CriticalSectionFrame { locks, suspended } = frame;
		drop(locks);
		restore_suspended_locks(&mut stack, suspended);
	});
}

/// Enters a one-object runtime critical section and returns an RAII guard.
#[must_use]
pub fn begin_critical_section(object: *mut PyObject) -> CriticalSectionGuard {
	CriticalSectionGuard::enter(object)
}

/// Enters a two-object runtime critical section in deterministic address order.
#[must_use]
pub fn begin_critical_section2(left: *mut PyObject, right: *mut PyObject) -> CriticalSectionGuard {
	CriticalSectionGuard::enter2(left, right)
}

/// Enters the legacy process-wide runtime critical section and returns a guard.
///
/// This is modeled as the global side-table key.
#[must_use]
pub fn enter_critical_section() -> CriticalSectionGuard {
	CriticalSectionGuard::enter(ptr::null_mut())
}

/// Returns whether this thread currently has an active runtime critical
/// section.
#[must_use]
pub fn critical_section_is_held() -> bool {
	CRITICAL_SECTION_STACK.with(|stack| !stack.borrow().is_empty())
}

/// Records a heap pointer write for future incremental collectors.
#[inline]
pub unsafe fn record_gc_write_barrier(slot: *mut *mut PyObject, value: *mut PyObject) {
	pon_gc::WriteBarrier::record(slot.cast::<*mut u8>(), value.cast::<u8>());
}

/// Stores a heap object pointer after routing it through the write barrier.
///
/// # Safety
///
/// `slot` must be valid for writes of one `*mut PyObject`.
#[inline]
pub unsafe fn store_heap_pointer(slot: *mut *mut PyObject, value: *mut PyObject) {
	unsafe { record_gc_write_barrier(slot, value) };
	unsafe {
		*slot = value;
	}
}
/// Acquires the legacy global critical section for generated-code callers.
#[unsafe(no_mangle)]
pub extern "C" fn pon_runtime_enter_critical_section() {
	push_critical_section([Some(GLOBAL_CRITICAL_SECTION_KEY), None]);
}

/// Releases the legacy global critical section for generated-code callers.
#[unsafe(no_mangle)]
pub extern "C" fn pon_runtime_leave_critical_section() {
	pop_critical_section();
}

/// Acquires a one-object critical section for generated-code callers.
#[unsafe(no_mangle)]
pub extern "C" fn pon_runtime_begin_critical_section(object: *mut PyObject) {
	push_critical_section(section_keys(object));
}

/// Releases the most recent one-object critical section for generated-code
/// callers.
#[unsafe(no_mangle)]
pub extern "C" fn pon_runtime_end_critical_section() {
	pop_critical_section();
}

/// Acquires a two-object critical section for generated-code callers.
#[unsafe(no_mangle)]
pub extern "C" fn pon_runtime_begin_critical_section2(left: *mut PyObject, right: *mut PyObject) {
	push_critical_section(section_keys2(left, right));
}

/// Releases the most recent two-object critical section for generated-code
/// callers.
#[unsafe(no_mangle)]
pub extern "C" fn pon_runtime_end_critical_section2() {
	pop_critical_section();
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pon_mutex_lock_allows_mutating_protected_value() {
		let mutex = PonMutex::new(41);

		{
			let mut guard = mutex.lock().expect("mutex should not be poisoned");
			*guard += 1;
		}

		assert_eq!(*mutex.lock().expect("mutex should not be poisoned"), 42);
	}

	#[test]
	fn pon_mutex_try_lock_reports_would_block_while_guard_is_held() {
		let mutex = PonMutex::new(0);
		let _guard = mutex.lock().expect("mutex should not be poisoned");

		match mutex.try_lock() {
			Err(TryLockError::WouldBlock) => {},
			other => panic!("expected WouldBlock while lock is held, got {other:?}"),
		}
	}

	#[test]
	fn pon_mutex_get_mut_and_into_inner_return_protected_value() {
		let mut mutex = PonMutex::new(vec![1]);

		mutex
			.get_mut()
			.expect("mutex should not be poisoned")
			.push(2);

		assert_eq!(mutex.into_inner().expect("mutex should not be poisoned"), vec![1, 2]);
	}

	#[test]
	fn critical_section_held_state_matches_build_mode() {
		assert!(!critical_section_is_held());

		{
			let _guard = enter_critical_section();
			assert!(critical_section_is_held());
		}

		assert!(!critical_section_is_held());
	}

	#[test]
	fn critical_section_sync_reentry_suspends_without_deadlock() {
		let first = Box::into_raw(Box::new(1_u8)) as *mut PyObject;
		let second = Box::into_raw(Box::new(2_u8)) as *mut PyObject;

		{
			let _outer = begin_critical_section(second);
			assert!(critical_section_is_held());

			{
				let _inner = begin_critical_section2(first, second);
				assert!(critical_section_is_held());
			}

			assert!(critical_section_is_held());
		}

		assert!(!critical_section_is_held());

		unsafe {
			drop(Box::from_raw(first.cast::<u8>()));
			drop(Box::from_raw(second.cast::<u8>()));
		}
	}

	#[test]
	fn critical_section_sync_begin2_orders_addresses_across_threads() {
		use std::{
			sync::{Arc, Barrier},
			thread,
		};

		let left = Box::into_raw(Box::new(1_u8)) as usize;
		let right = Box::into_raw(Box::new(2_u8)) as usize;
		let barrier = Arc::new(Barrier::new(2));

		let first_barrier = Arc::clone(&barrier);
		let first = thread::spawn(move || {
			first_barrier.wait();
			for _ in 0..256 {
				let _guard = begin_critical_section2(left as *mut PyObject, right as *mut PyObject);
				thread::yield_now();
			}
		});

		let second_barrier = Arc::clone(&barrier);
		let second = thread::spawn(move || {
			second_barrier.wait();
			for _ in 0..256 {
				let _guard = begin_critical_section2(right as *mut PyObject, left as *mut PyObject);
				thread::yield_now();
			}
		});

		first.join().expect("first locker thread should finish");
		second.join().expect("second locker thread should finish");

		unsafe {
			drop(Box::from_raw(left as *mut u8));
			drop(Box::from_raw(right as *mut u8));
		}
	}

	/// Fake object addresses on a 16-byte grid; the lock table never reads them.
	fn fake_object(index: usize) -> *mut PyObject {
		(0x7f00_0000_0000usize + index * 16) as *mut PyObject
	}

	#[test]
	fn object_critical_section_keys_stay_inside_the_fixed_stripe_table() {
		for index in 0..200_000 {
			let key = critical_section_key(fake_object(index));
			assert_ne!(key, GLOBAL_CRITICAL_SECTION_KEY);
			assert!(key <= OBJECT_CRITICAL_SECTION_STRIPES, "key {key} is outside the table");
		}
	}

	#[test]
	fn objects_on_one_stripe_are_locked_once_without_deadlock() {
		let first = fake_object(0);
		let first_key = critical_section_key(first);
		let second = (1..)
			.map(fake_object)
			.find(|candidate| critical_section_key(*candidate) == first_key)
			.expect("a colliding address exists within a few thousand objects");
		assert_ne!(first, second);

		// One section over both objects takes the shared stripe a single time.
		let _both = begin_critical_section2(first, second);
		// Entering either object again is re-entry on a lock this thread holds.
		let _again = begin_critical_section(second);
	}

	#[test]
	fn guard_returns_to_the_frame_that_held_it_when_two_frames_share_a_key() {
		use std::{sync::mpsc, thread, time::Duration};

		// Outer frame owns stripe S.  A middle frame over {an object on S, another
		// stripe} suspends it and takes S itself, so two frames now own S.  An inner
		// frame on a third stripe then suspends the middle frame.  Restoring the
		// guard to the outermost owner instead of the middle one would leave the
		// middle frame's own release a no-op and deadlock its restore of S.
		let outer = fake_object(0);
		let stripe = critical_section_key(outer);
		let same_stripe = (1..)
			.map(fake_object)
			.find(|candidate| critical_section_key(*candidate) == stripe)
			.expect("a colliding address exists");
		let other = (1..)
			.map(fake_object)
			.find(|candidate| critical_section_key(*candidate) != stripe)
			.expect("a different stripe exists");
		let third = (1..)
			.map(fake_object)
			.find(|candidate| {
				let key = critical_section_key(*candidate);
				key != stripe && key != critical_section_key(other)
			})
			.expect("a third stripe exists");

		// Raw pointers are not `Send`; the lock table never reads these addresses.
		let [outer, same_stripe, other, third] =
			[outer, same_stripe, other, third].map(|object| object as usize);
		let (done, finished) = mpsc::channel();
		let worker = thread::spawn(move || {
			let outer_guard = begin_critical_section(outer as *mut PyObject);
			let middle = begin_critical_section2(same_stripe as *mut PyObject, other as *mut PyObject);
			let inner = begin_critical_section(third as *mut PyObject);
			drop(inner);
			drop(middle);
			drop(outer_guard);
			done.send(()).expect("the test is still waiting");
		});
		finished
			.recv_timeout(Duration::from_secs(20))
			.expect("nested critical sections deadlocked");
		worker.join().expect("the nesting thread should finish");
	}

	#[test]
	fn nested_sections_over_colliding_objects_neither_deadlock_nor_lose_exclusion() {
		use std::{
			sync::{Arc, atomic::AtomicUsize, mpsc},
			thread,
			time::Duration,
		};

		const THREADS: usize = 8;
		const ROUNDS: usize = 1500;

		// A pool where several objects share a stripe, so nesting often meets a key
		// that another frame of the same thread already owns.
		let first = fake_object(0);
		let first_key = critical_section_key(first);
		let mut pool = vec![first];
		pool.extend(
			(1..)
				.map(fake_object)
				.filter(|candidate| critical_section_key(*candidate) == first_key)
				.take(5),
		);
		let second = (1..)
			.map(fake_object)
			.find(|candidate| critical_section_key(*candidate) != first_key)
			.expect("a second stripe exists");
		let second_key = critical_section_key(second);
		pool.push(second);
		pool.extend(
			(1..)
				.map(fake_object)
				.filter(|candidate| critical_section_key(*candidate) == second_key)
				.skip(1)
				.take(5),
		);
		pool.extend(
			(1..)
				.map(fake_object)
				.filter(|candidate| {
					let key = critical_section_key(*candidate);
					key != first_key && key != second_key
				})
				.take(6),
		);
		let pool: Arc<Vec<usize>> =
			Arc::new(pool.into_iter().map(|object| object as usize).collect());
		let counters: Arc<Vec<AtomicUsize>> =
			Arc::new((0..pool.len()).map(|_| AtomicUsize::new(0)).collect());

		let (done, finished) = mpsc::channel();
		let mut workers = Vec::new();
		for seed in 0..THREADS {
			let pool = Arc::clone(&pool);
			let counters = Arc::clone(&counters);
			let done = done.clone();
			workers.push(thread::spawn(move || {
				let mut state = 0x9e37_79b9_7f4a_7c15u64 ^ ((seed as u64 + 1) << 17);
				let mut next = move |bound: usize| {
					state ^= state << 13;
					state ^= state >> 7;
					state ^= state << 17;
					(state % bound as u64) as usize
				};
				let mut increments = vec![0usize; pool.len()];
				for _ in 0..ROUNDS {
					let mut guards = Vec::new();
					for _ in 0..1 + next(3) {
						let (a, b) = (next(pool.len()), next(pool.len()));
						guards.push(if next(2) == 0 {
							begin_critical_section(pool[a] as *mut PyObject)
						} else {
							begin_critical_section2(pool[a] as *mut PyObject, pool[b] as *mut PyObject)
						});
					}
					// Innermost section on one object: a non-atomic read-modify-write that
					// loses updates if two threads are ever inside it together.
					let target = next(pool.len());
					let inner = begin_critical_section(pool[target] as *mut PyObject);
					let seen = counters[target].load(Ordering::Relaxed);
					thread::yield_now();
					counters[target].store(seen + 1, Ordering::Relaxed);
					increments[target] += 1;
					drop(inner);
					while let Some(guard) = guards.pop() {
						drop(guard);
					}
				}
				done.send(increments).expect("the test is still waiting");
			}));
		}
		drop(done);

		let mut expected = vec![0usize; pool.len()];
		for _ in 0..THREADS {
			let increments = finished
				.recv_timeout(Duration::from_secs(60))
				.expect("nested critical sections deadlocked or a worker panicked");
			for (total, add) in expected.iter_mut().zip(increments) {
				*total += add;
			}
		}
		for worker in workers {
			worker.join().expect("a locking thread should finish");
		}
		for (index, counter) in counters.iter().enumerate() {
			assert_eq!(
				counter.load(Ordering::Relaxed),
				expected[index],
				"object {index} lost updates, so two threads were inside its section together"
			);
		}
	}

	#[test]
	fn a_lock_is_kept_for_a_thread_that_waited_long() {
		let _state = crate::thread_state::test_state_lock();
		for late in [false, true] {
			let (queue, mutex) = (WaitQueue::new(), std::sync::Mutex::new(()));
			let before = std::time::Instant::now() - core::time::Duration::from_millis(20);
			let since = late.then_some(before);
			std::thread::scope(|scope| {
				let waiter = scope.spawn(|| queue.wait(mutex.lock().unwrap(), None, since, None));
				let kept = loop {
					let _guard = mutex.lock().unwrap();
					if !queue.waiters().is_empty() {
						break queue.wake_first();
					}
				};
				// On a slow machine, the other one can be late too.
				assert!(kept || !late);
				assert_eq!(waiter.join().unwrap(), kept);
			});
		}
		assert!(!WaitQueue::new().wake_first());
	}
}
