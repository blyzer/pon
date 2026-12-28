//! The real pending-signal state under Loom: a signal that a handler has
//! recorded is either taken or still announced by the flag.
#![cfg(loom)]
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use loom::{sync::Arc, thread};
use standalone::pending::PendingSignals;

/// `earlier`: the flag and another signal are already set when the race starts.
fn check(name: &str, earlier: bool) {
	let runs = std::sync::Arc::new(AtomicUsize::new(0));
	let counter = runs.clone();
	loom::model(move || {
		counter.fetch_add(1, Relaxed);
		let pending = Arc::new(PendingSignals::new());
		if earlier {
			pending.mark(0, 1 << 2);
		}
		let handler = {
			let pending = pending.clone();
			thread::spawn(move || pending.mark(0, 1 << 10))
		};
		let taken = if pending.any() { pending.take()[0] } else { 0 };
		handler.join().unwrap();
		assert!(taken & 1 << 10 != 0 || pending.any(), "signal recorded, flag clear (schedule {})", counter.load(Relaxed));
	});
	println!("{name}: {} schedules", runs.load(Relaxed));
}

#[test]
fn first_signal() {
	check("one signal", false);
}

#[test]
fn second_signal() {
	check("a signal during the drain of an earlier one", true);
}
