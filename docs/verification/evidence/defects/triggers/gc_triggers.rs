//! Direct triggers for D01, D02, D03, D04 through pon-gc's public API.
//! Copy to pon-gc/tests/gc_triggers.rs and run:
//!   cargo test -p pon-gc --test gc_triggers -- --test-threads=1
use pon_gc::*;

struct Roots(Vec<*mut u8>);
impl RootSource for Roots {
	fn for_each_root(&mut self, visitor: &mut dyn FnMut(*mut u8)) {
		self.0.iter().copied().for_each(visitor);
	}
}
unsafe extern "C" fn no_trace(_: *mut u8, _: &mut dyn FnMut(*mut u8)) {}
const T: TypeId = TypeId(1);

/// D01: a survivor behind a freed large object must still be found next cycle.
#[test]
fn d01_large_survivor_is_marked_in_the_second_cycle() {
	let heap = Heap::new();
	heap.register_type(T, GcTypeInfo { size: 4096, trace: no_trace, finalize: None });
	let objects: Vec<_> = (0..8).map(|_| heap.alloc(4096, T)).collect();
	let kept = objects[5];
	for _ in 0..4 {
		heap.collect(&mut Roots(vec![kept]));
	}
	assert_eq!(heap.stats().objects, 1);
	assert!(heap.describe_objects(&[kept])[0].is_some());
}

/// D02: a reused slot is handed out zeroed, as `Heap::alloc` promises.
#[test]
fn d02_reused_slots_are_zeroed() {
	let heap = Heap::new();
	heap.register_type(T, GcTypeInfo { size: 16, trace: no_trace, finalize: None });
	let first = heap.alloc(16, T);
	unsafe { first.write_bytes(0xAB, 16) };
	heap.collect(&mut Roots(Vec::new()));
	heap.collect(&mut Roots(Vec::new()));
	let second = heap.alloc(16, T);
	assert_eq!(second, first, "the slot is reused");
	assert_eq!(unsafe { *second.cast::<[u8; 16]>() }, [0; 16]);
}

/// D03: dead objects with user code do not count as reachable.
#[test]
fn d03_dead_objects_with_user_code_are_not_reachable() {
	unsafe fn needs(_: *mut u8) -> bool {
		true
	}
	unsafe extern "C" fn run(_: *mut u8) {}
	let heap = Heap::new();
	heap.register_type(T, GcTypeInfo { size: 16, trace: no_trace, finalize: None });
	heap.register_code_finalizer(T, CodeFinalizer { needs, run, releases: true });
	for _ in 0..1000 {
		heap.alloc(16, T);
	}
	heap.collect(&mut Roots(Vec::new()));
	assert_eq!(heap.reachable_bytes(), 0);
}

/// D04: a waiting thread is always woken. Reports a lost wake-up as a hang of
/// more than 5 s. The window is a few instructions, so this needs luck.
#[test]
fn d04_waiters_are_always_woken() {
	use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
	let rounds: u64 = std::env::var("ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(300_000);
	let handshake = Arc::new(GcHandshake::new());
	let done = Arc::new(AtomicU64::new(0));
	let go = Arc::new(AtomicU64::new(0));
	let waiter = {
		let (handshake, done, go) = (handshake.clone(), done.clone(), go.clone());
		std::thread::spawn(move || {
			for round in 1..=rounds {
				while go.load(Ordering::Acquire) < round {
					core::hint::spin_loop();
				}
				handshake.wait_for_resume();
				done.store(round, Ordering::Release);
			}
		})
	};
	for round in 1..=rounds {
		handshake.request_stop();
		go.store(round, Ordering::Release);
		for _ in 0..round % 200 {
			core::hint::spin_loop();
		}
		handshake.resume();
		let start = std::time::Instant::now();
		while done.load(Ordering::Acquire) < round {
			if start.elapsed().as_secs() > 5 {
				// Not `panic!`: the waiter never ends, so it could not be joined.
				let _ = std::fs::write("/dev/stderr", format!("LOST WAKE-UP in round {round}\n"));
				std::process::exit(101);
			}
		}
	}
	waiter.join().unwrap();
}
