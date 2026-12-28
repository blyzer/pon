//! Every schedule of the real stop handshake.
//!
//! RUSTFLAGS="--cfg loom -Cforce-frame-pointers=yes" \
//!   cargo test --release -p pon-gc --test loom_handshake -- --nocapture --test-threads=1
#![cfg(loom)]

use std::sync::atomic::{AtomicUsize, Ordering};

use loom::{
	cell::UnsafeCell,
	sync::{Arc, Mutex},
	thread,
};
use pon_gc::*;

/// Runs a model and prints how many schedules it took.
fn check(name: &str, model: impl Fn() + Sync + Send + 'static) {
	let runs = std::sync::Arc::new(AtomicUsize::new(0));
	let counter = runs.clone();
	let start = std::time::Instant::now();
	let mut builder = loom::model::Builder::new();
	builder.preemption_bound = std::env::var("BOUND").ok().and_then(|v| v.parse().ok());
	builder.check(move || {
		counter.fetch_add(1, Ordering::Relaxed);
		model();
	});
	println!("{name}: {} schedules, {:?}", runs.load(Ordering::Relaxed), start.elapsed());
}

/// A thread that saw the stop request always wakes up again.
#[test]
fn resume_wakes_a_waiting_thread() {
	check("one waiter", || {
		let handshake = Arc::new(GcHandshake::new());
		handshake.request_stop();
		let waiter = {
			let handshake = handshake.clone();
			thread::spawn(move || {
				handshake.ack_stop();
				handshake.wait_for_resume();
			})
		};
		handshake.resume();
		waiter.join().unwrap();
		assert!(!handshake.stop_requested());
	});
}

#[test]
fn resume_wakes_two_waiting_threads() {
	check("two waiters", || {
		let handshake = Arc::new(GcHandshake::new());
		handshake.request_stop();
		let waiters: Vec<_> = (0..2)
			.map(|_| {
				let handshake = handshake.clone();
				thread::spawn(move || handshake.wait_for_resume())
			})
			.collect();
		handshake.resume();
		for waiter in waiters {
			waiter.join().unwrap();
		}
	});
}

/// The global functions as `pon-runtime` uses them. The state lock and the loop
/// in `safepoint` are copied from `sync.rs::park_for_collection` and
/// `leave_stopped_state`; the collector's from `abi.rs::collect_stopped`.
/// The cell stands for the thread's stack and objects: only a running thread
/// or a collector that found it stopped may touch it.
struct Thread {
	stopped: Mutex<bool>,
	objects: UnsafeCell<u32>,
}

impl Thread {
	fn safepoint(&self) {
		if !gc_stop_requested() {
			return;
		}
		*self.stopped.lock().unwrap() = true;
		loop {
			{
				let mut stopped = self.stopped.lock().unwrap();
				if !gc_stop_requested() {
					*stopped = false;
					return;
				}
			}
			ack_global_stop();
			wait_for_global_resume();
			thread::yield_now();
		}
	}

	fn run(&self) {
		self.objects.with_mut(|cell| unsafe { *cell += 1 });
	}
}

fn collect(mutator: &Thread, done: &loom::sync::atomic::AtomicBool) {
	request_global_stop();
	while !*mutator.stopped.lock().unwrap() {
		if done.load(loom::sync::atomic::Ordering::Acquire) {
			break;
		}
		thread::yield_now();
	}
	global_handshake().set_phase(GcPhase::Collecting);
	mutator.objects.with_mut(|cell| unsafe { *cell += 1 });
	resume_global_stop();
}

fn stop_model(collections: usize) {
	let mutator = Arc::new(Thread { stopped: Mutex::new(false), objects: UnsafeCell::new(0) });
	let done = Arc::new(loom::sync::atomic::AtomicBool::new(false));
	let running = {
		let (mutator, done) = (mutator.clone(), done.clone());
		thread::spawn(move || {
			mutator.run();
			mutator.safepoint();
			mutator.run();
			done.store(true, loom::sync::atomic::Ordering::Release);
		})
	};
	for _ in 0..collections {
		collect(&mutator, &done);
	}
	running.join().unwrap();
	assert!(!gc_stop_requested());
	// Not the phase: Loom may return `Stopped` here, which C11 forbids. It does
	// not keep a successful exchange next to the store that it read.
}

#[test]
fn the_collector_never_touches_a_running_thread() {
	check("stop protocol, one collection", || stop_model(1));
}

#[test]
fn the_collector_never_touches_a_running_thread_twice() {
	check("stop protocol, two collections", || stop_model(2));
}
