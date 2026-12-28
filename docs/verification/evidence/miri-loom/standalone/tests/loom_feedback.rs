//! The real `FeedbackCell` under Loom.
#![cfg(loom)]
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use loom::{sync::Arc, thread};
use standalone::feedback::*;

const A: usize = 0xA0;
const B: usize = 0xB0;

fn record(ty: usize, version: u32) -> AttrIC {
	AttrIC { type_version: version, kind: AttrCacheKind::Descriptor, offset: 0, descriptor: ty + 1 }
}

/// A hit for type A must hold A's descriptor, whatever other threads record.
fn check(name: &str, writers: &'static [(usize, u32)]) {
	let runs = std::sync::Arc::new(AtomicUsize::new(0));
	let counter = runs.clone();
	let start = std::time::Instant::now();
	let mut builder = loom::model::Builder::new();
	builder.preemption_bound = std::env::var("BOUND").ok().and_then(|v| v.parse().ok());
	builder.check(move || {
		counter.fetch_add(1, Relaxed);
		let cell = Arc::new(FeedbackCell::default());
		cell.record_attr(A, record(A, 1));
		let threads: Vec<_> = writers
			.iter()
			.map(|&(ty, version)| {
				let cell = cell.clone();
				thread::spawn(move || cell.record_attr(ty, record(ty, version)))
			})
			.collect();
		if let Some(ic) = cell.attr_hit(A, 1) {
			assert_eq!(ic.descriptor, A + 1, "type A paired with another type's descriptor (schedule {})", counter.load(Relaxed));
		}
		for thread in threads {
			thread.join().unwrap();
		}
	});
	println!("{name}: {} schedules, {:?}", runs.load(Relaxed), start.elapsed());
}

#[test]
fn equal_versions() {
	check("both types at version 1", &[(B, 1)]);
}

#[test]
fn unique_versions() {
	check("versions 1 and 2", &[(B, 2)]);
}

#[test]
fn unique_versions_two_writers() {
	check("versions 1, 2 and 3", &[(B, 2), (0xC0, 3)]);
}
