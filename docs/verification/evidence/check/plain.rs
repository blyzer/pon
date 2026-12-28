//! Is Loom needed? The same questions with ordinary threads on the real files.
#![cfg(not(loom))]
use std::{sync::atomic::{AtomicBool, Ordering::Relaxed}, thread, time::Instant};
use standalone::{feedback::*, pending::PendingSignals};
fn record(ty: usize, version: u32) -> AttrIC {
	AttrIC { type_version: version, kind: AttrCacheKind::Descriptor, offset: 0, descriptor: ty + 1 }
}
fn mixed(vb: u32) -> (u64, u64) {
	let (cell, stop) = (FeedbackCell::default(), AtomicBool::new(false));
	let (mut wrong, mut hits) = (0, 0);
	let begin = Instant::now();
	let mut first = None;
	thread::scope(|s| {
		s.spawn(|| while !stop.load(Relaxed) { cell.record_attr(0xB0, record(0xB0, vb)); });
		for i in 0..20_000_000u64 {
			if i % 4 == 0 { cell.record_attr(0xA0, record(0xA0, 1)); }
			if let Some(ic) = cell.attr_hit(0xA0, 1) {
				hits += 1;
				if ic.descriptor != 0xA1 { wrong += 1; first.get_or_insert((i, begin.elapsed())); }
			}
		}
		stop.store(true, Relaxed);
	});
	println!("version of B {vb}: {wrong} wrong of {hits} hits, first at {first:?}, total {:?}", begin.elapsed());
	(wrong, hits)
}
#[test]
fn c1_equal_versions() { assert_eq!(mixed(1).0, 0); }
#[test]
fn c1_unique_versions() { assert_eq!(mixed(2).0, 0); }
#[test]
fn c2_signal() {
	let mut lost = 0;
	for _ in 0..200_000 {
		let p = PendingSignals::new();
		p.mark(0, 4);
		let taken = thread::scope(|s| { let t = s.spawn(|| p.mark(0, 1 << 10)); let w = p.take()[0]; t.join().unwrap(); w });
		if taken & 1 << 10 == 0 && !p.any() { lost += 1; }
	}
	println!("lost {lost}"); assert_eq!(lost, 0);
}
