//! `PON_GC_STATS` diagnostics: heap census and root-retention report.
//!
//! Set `PON_GC_STATS=1` for one line per collection on stderr, or `2` for a
//! per-family and per-type table. Unset (or `0`) costs one cached environment
//! read per collection and nothing else.
//!
//! **Not free when enabled.** Every collection then takes the heap lock and
//! walks every span for the census, and replays every registry entry a second
//! time. On a large heap with frequent collections that is a measurable
//! slowdown, so use it to investigate, not as a default. See
//! `docs/gc-diagnostics.md`.
//!
//! The report answers two questions a valgrind run cannot, because everything
//! the root registries reference is still reachable at exit:
//!
//! * What is the heap made of after this collection, by type?
//! * How many leaked-box holders has each [`crate::gcroot::RootRegistry`]
//!   family accumulated, and which GC-heap objects do they keep pinned?
//!
//! The "pinned" figures are a lower bound: only registries built with
//! [`crate::gcroot::RootRegistry::named`] are counted. Leaked boxes that are
//! rooted some other way, or not rooted at all, are invisible here.
//!
//! Registry numbers are sampled just before marking, with the runtime lock held
//! (the same conditions under which a collection replays the holders). The heap
//! census is taken just after the collection, so it shows survivors.

use std::{
	env,
	fmt::Write as _,
	sync::{
		Mutex, OnceLock,
		atomic::{AtomicUsize, Ordering},
	},
};

use pon_gc::Heap;

use crate::gcroot;

/// Objects in one pinned family grouped by GC type.
struct PinnedType {
	type_id: u32,
	objects: usize,
	bytes:   usize,
}

/// What one registry family keeps alive.
struct Family {
	name:         &'static str,
	/// Leaked holders ever registered (never shrinks).
	entries:      usize,
	/// Distinct GC-heap objects those holders reference right now.
	pinned:       usize,
	pinned_bytes: usize,
	/// Reported pointers that are not GC allocations (other leaked boxes).
	non_heap:     usize,
	by_type:      Vec<PinnedType>,
}

/// Registry samples carried from just before marking to just after it.
pub(crate) struct Sample {
	families: Vec<Family>,
}

/// Printing level: 0 off, 1 summary line, 2 detailed tables.
fn level() -> u8 {
	static LEVEL: OnceLock<u8> = OnceLock::new();
	*LEVEL.get_or_init(|| match env::var("PON_GC_STATS").ok().as_deref() {
		None | Some("" | "0") => 0,
		Some("2") => 2,
		Some(_) => 1,
	})
}

/// Samples every named registry. Call with the runtime lock held, after the
/// root set has been gathered and before marking starts.
pub(crate) fn begin(heap: &Heap) -> Option<Sample> {
	if level() == 0 {
		return None;
	}
	let mut families = Vec::new();
	for snapshot in gcroot::snapshot_named_registries() {
		let pointers: Vec<*mut u8> = snapshot
			.held
			.iter()
			.map(|&object| object.cast::<u8>())
			.collect();
		let described = heap.describe_objects(&pointers);
		let mut by_type: Vec<PinnedType> = Vec::new();
		let (mut pinned, mut pinned_bytes, mut non_heap) = (0, 0, 0);
		for info in described {
			let Some(info) = info else {
				non_heap += 1;
				continue;
			};
			pinned += 1;
			pinned_bytes += info.bytes;
			match by_type.iter_mut().find(|t| t.type_id == info.type_id) {
				Some(entry) => {
					entry.objects += 1;
					entry.bytes += info.bytes;
				},
				None => {
					by_type.push(PinnedType { type_id: info.type_id, objects: 1, bytes: info.bytes })
				},
			}
		}
		by_type.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.type_id.cmp(&b.type_id)));
		families.push(Family {
			name: snapshot.name,
			entries: snapshot.entries,
			pinned,
			pinned_bytes,
			non_heap,
			by_type,
		});
	}
	families.sort_by(|a, b| b.entries.cmp(&a.entries).then(a.name.cmp(b.name)));
	Some(Sample { families })
}

/// Prints the report for the collection that just finished.
pub(crate) fn finish(heap: &Heap, sample: Option<Sample>) {
	static COLLECTION: AtomicUsize = AtomicUsize::new(0);
	static PRINT: Mutex<()> = Mutex::new(());
	let Some(sample) = sample else {
		return;
	};
	let number = COLLECTION.fetch_add(1, Ordering::Relaxed) + 1;
	let stats = heap.stats();
	let mut text = render(number, level(), &stats, heap.live_bytes(), &sample.families);
	text.push_str(&render_malloc(
		number,
		level(),
		&crate::allocstats::snapshot(),
		crate::allocstats::process_memory(),
		&crate::allocsites::snapshot(if level() >= 2 { SITE_ROWS } else { 0 }),
	));
	crate::allocsites::dump_to_file();
	let _guard = PRINT.lock().unwrap_or_else(|poison| poison.into_inner());
	eprint!("{text}");
}

/// Memory outside the GC heap: process totals from `/proc` and, when the
/// counting allocator is registered (`--features alloc-stats`), the live
/// system-allocator total with a size histogram.
fn render_malloc(
	number: usize,
	level: u8,
	alloc: &crate::allocstats::Snapshot,
	process: Option<(usize, usize, usize)>,
	sites: &crate::allocsites::SiteSnapshot,
) -> String {
	let mut out = String::new();
	let mut line = format!("[pon-gc #{number}]");
	if let Some((size, rss, hwm)) = process {
		let _ =
			write!(line, " process VmSize {} VmRSS {} VmHWM {}", human(size), human(rss), human(hwm));
	}
	if alloc.active() {
		let _ = write!(
			line,
			" | malloc live {} in {} allocations (peak {})",
			human(alloc.live_bytes),
			alloc.live_count,
			human(alloc.peak_bytes),
		);
	} else {
		line.push_str(" | malloc not counted (build with --features alloc-stats)");
	}
	let _ = writeln!(out, "{line}");
	if level < 2 || !alloc.active() {
		return out;
	}
	let _ = writeln!(out, "  malloc live by size class (largest first, outside the GC heap):");
	for class in alloc.classes.iter().take(8) {
		let _ = writeln!(
			out,
			"    {:>10} - {:<10} {:>12} allocations {:>10}",
			human(1usize << class.shift),
			human((1usize << (class.shift + 1)) - 1),
			class.count,
			human(class.bytes),
		);
	}
	render_sites(&mut out, sites);
	out
}

/// Rows of the allocation-site table printed at level 2.
const SITE_ROWS: usize = 12;
/// Frames printed per site.
const SITE_FRAMES: usize = 8;

/// Estimated live malloc bytes by call stack, from the sampling allocator.
/// Frames print as `module+0xoffset`; resolve them with
/// `scripts/gc-stress/alloc-sites.py`, or `addr2line -Cfie <binary> <offset>`.
fn render_sites(out: &mut String, sites: &crate::allocsites::SiteSnapshot) {
	let Some(interval) = sites.interval else {
		let _ = writeln!(out, "  malloc allocation sites: sampling off (PON_ALLOC_SAMPLE_KIB=0)");
		return;
	};
	if sites.sites.is_empty() {
		return;
	}
	let _ = writeln!(
		out,
		"  malloc live by allocation site (estimate, sampled every {}; {} samples dropped, {} for a \
		 full site table):",
		human(interval),
		sites.dropped,
		sites.sites_full,
	);
	for site in &sites.sites {
		let _ = writeln!(
			out,
			"    ~{} live in ~{} samples ({} allocated in total)",
			human(site.live_bytes),
			site.samples,
			human(site.total),
		);
		for frame in site.frames.iter().take(SITE_FRAMES) {
			let _ = writeln!(out, "        {}", crate::allocsites::describe_frame(*frame));
		}
	}
}

fn render(
	number: usize,
	level: u8,
	stats: &pon_gc::HeapStats,
	live_bytes_estimate: usize,
	families: &[Family],
) -> String {
	let entries: usize = families.iter().map(|f| f.entries).sum();
	let pinned: usize = families.iter().map(|f| f.pinned).sum();
	let pinned_bytes: usize = families.iter().map(|f| f.pinned_bytes).sum();
	let mut out = String::new();
	let _ = writeln!(
		out,
		"[pon-gc #{number}] heap {} objects {} (large {}, est. live {}) | named root registries \
		 {entries} holders pin {pinned} objects {} (lower bound)",
		stats.objects,
		human(stats.bytes),
		stats.large_objects,
		human(live_bytes_estimate),
		human(pinned_bytes),
	);
	if level < 2 {
		return out;
	}
	let _ = writeln!(out, "  heap by type (top 12 of {}):", stats.types.len());
	for t in stats.types.iter().take(12) {
		let _ = writeln!(
			out,
			"    {:<26} {:>10} objects {:>10}",
			type_name(t.type_id),
			t.objects,
			human(t.bytes),
		);
	}
	let _ = writeln!(
		out,
		"  named root registries (holders never shrink; pinned figures are a lower bound):"
	);
	for f in families {
		let _ = writeln!(
			out,
			"    {:<18} {:>10} holders  pin {:>8} objects {:>10}  ({} non-heap refs)",
			f.name,
			f.entries,
			f.pinned,
			human(f.pinned_bytes),
			f.non_heap,
		);
		for t in f.by_type.iter().take(3) {
			let _ = writeln!(
				out,
				"        pins {:<22} {:>8} objects {:>10}",
				type_name(t.type_id),
				t.objects,
				human(t.bytes),
			);
		}
	}
	out
}

fn human(bytes: usize) -> String {
	const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
	let mut value = bytes as f64;
	let mut unit = 0;
	while value >= 1024.0 && unit + 1 < UNITS.len() {
		value /= 1024.0;
		unit += 1;
	}
	if unit == 0 {
		format!("{bytes} B")
	} else {
		format!("{value:.1} {}", UNITS[unit])
	}
}

/// Registered GC type ids with a readable name, copied by hand from the
/// `TYPE_ID_*` constants in this crate (the
/// `type_names_match_every_type_id_constant` test fails when they drift). Ids
/// not listed print as `type#N`.
const TYPE_NAMES: &[(u32, &str)] = &[
	(1, "type"),
	(2, "long"),
	(113, "wide_long"),
	(3, "unicode"),
	(4, "function"),
	(5, "none"),
	(6, "exception"),
	(7, "not_implemented"),
	(8, "exception_group"),
	(9, "ellipsis"),
	(10, "heap_instance"),
	(11, "weakref"),
	(12, "instance_dict_view"),
	(13, "instance_dict_iter"),
	(14, "class_dict_view"),
	(21, "list"),
	(22, "tuple"),
	(23, "range"),
	(24, "slice"),
	(25, "seq_iter"),
	(30, "generator"),
	(31, "coroutine"),
	(32, "frame"),
	(33, "gen_frame"),
	(34, "traceback"),
	(35, "frame_locals_proxy"),
	(36, "async_generator"),
	(37, "async_gen_awaitable"),
	(38, "async_gen_wrapped"),
	(40, "cell"),
	(41, "classmethod"),
	(42, "staticmethod"),
	(43, "property"),
	(44, "method"),
	(47, "float"),
	(48, "complex"),
	(49, "bytes"),
	(101, "dict"),
	(102, "dict_iter"),
	(104, "set"),
	(105, "set_iter"),
	(106, "frozenset"),
	(107, "dict_subclass_instance"),
	(108, "payload_subclass_instance"),
	(109, "list_subclass_instance"),
	(110, "tuple_subclass_instance"),
	(111, "dict_view"),
	(112, "dict_proxy"),
	(120, "native_file"),
	(140, "capi_instance"),
	(141, "capi_cfunction"),
	(142, "capi_slot_wrapper"),
	(143, "capi_code"),
	(144, "capi_capsule"),
	(45, "deque"),
	(46, "deque_iter"),
];

/// `pon_runtime::native::itertools::PyItertoolsChain` -> `PyItertoolsChain`.
fn short_layout_name(path: &str) -> String {
	path.rsplit("::").next().unwrap_or(path).to_owned()
}

fn type_name(type_id: u32) -> String {
	TYPE_NAMES
		.iter()
		.find(|(id, _)| *id == type_id)
		.map(|(_, name)| (*name).to_owned())
		.or_else(|| crate::gcroot::dynamic_type_name(type_id).map(short_layout_name))
		.unwrap_or_else(|| format!("type#{type_id}"))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn human_sizes_pick_the_largest_whole_unit() {
		assert_eq!(human(0), "0 B");
		assert_eq!(human(1023), "1023 B");
		assert_eq!(human(1024), "1.0 KiB");
		assert_eq!(human(5 * 1024 * 1024 + 512 * 1024), "5.5 MiB");
	}

	#[test]
	fn type_names_are_unique_and_unknown_ids_are_numbered() {
		let mut ids: Vec<u32> = TYPE_NAMES.iter().map(|(id, _)| *id).collect();
		ids.sort_unstable();
		ids.dedup();
		assert_eq!(ids.len(), TYPE_NAMES.len());
		assert_eq!(type_name(3), "unicode");
		assert_eq!(type_name(65_000), "type#65000");
	}

	#[test]
	fn render_summarizes_holders_and_lists_families_at_level_two() {
		let stats = pon_gc::HeapStats {
			objects:       10,
			bytes:         2048,
			large_objects: 1,
			spans:         1,
			types:         vec![pon_gc::TypeStats { type_id: 3, objects: 10, bytes: 2048 }],
		};
		let families = vec![Family {
			name:         "str_iterator",
			entries:      1_000,
			pinned:       4,
			pinned_bytes: 256,
			non_heap:     0,
			by_type:      vec![PinnedType { type_id: 3, objects: 4, bytes: 256 }],
		}];
		let one = render(7, 1, &stats, 4096, &families);
		assert_eq!(one.lines().count(), 1);
		assert!(one.contains("[pon-gc #7]"));
		assert!(one.contains("1000 holders pin 4 objects 256 B"));
		let two = render(7, 2, &stats, 4096, &families);
		assert!(two.contains("str_iterator"));
		assert!(two.contains("pins unicode"));
	}

	#[test]
	fn render_malloc_reports_process_memory_and_size_classes() {
		let no_sites = crate::allocsites::SiteSnapshot {
			interval:   Some(262_144),
			dropped:    0,
			sites_full: 0,
			sites:      Vec::new(),
		};
		let off = crate::allocstats::Snapshot {
			live_bytes: 0,
			live_count: 0,
			peak_bytes: 0,
			classes:    Vec::new(),
		};
		let text = render_malloc(3, 2, &off, Some((8192, 4096, 6144)), &no_sites);
		assert!(text.contains("process VmSize 8.0 KiB VmRSS 4.0 KiB VmHWM 6.0 KiB"), "{text}");
		assert!(text.contains("malloc not counted"));
		assert_eq!(text.lines().count(), 1);

		let on = crate::allocstats::Snapshot {
			live_bytes: 1 << 20,
			live_count: 7,
			peak_bytes: 2 << 20,
			classes:    vec![crate::allocstats::SizeClass { shift: 12, count: 5, bytes: 20480 }],
		};
		let one = render_malloc(3, 1, &on, None, &no_sites);
		assert!(one.contains("malloc live 1.0 MiB in 7 allocations (peak 2.0 MiB)"), "{one}");
		assert_eq!(one.lines().count(), 1);
		let two = render_malloc(3, 2, &on, None, &no_sites);
		assert!(two.contains("by size class"));
		assert!(two.contains("5 allocations"));
	}

	/// Collects every `const TYPE_ID_<NAME>: ... = ...TypeId(<N>);` under
	/// `src/`, so a new GC type id cannot silently print as `type#N`.
	fn declared_type_ids() -> Vec<(u32, String)> {
		fn walk(dir: &std::path::Path, out: &mut Vec<(u32, String)>) {
			for entry in std::fs::read_dir(dir).expect("read source dir") {
				let path = entry.expect("dir entry").path();
				if path.is_dir() {
					walk(&path, out);
				} else if path.extension().is_some_and(|ext| ext == "rs") {
					let text = std::fs::read_to_string(&path).expect("read source");
					for line in text.lines() {
						let line = line.trim_start();
						let Some(rest) = line
							.strip_prefix("pub(crate) const TYPE_ID_")
							.or_else(|| line.strip_prefix("pub const TYPE_ID_"))
							.or_else(|| line.strip_prefix("const TYPE_ID_"))
						else {
							continue;
						};
						let Some((name, tail)) = rest.split_once(':') else {
							continue;
						};
						let Some(open) = tail.find("TypeId(") else {
							continue;
						};
						let digits: String = tail[open + 7..]
							.chars()
							.take_while(char::is_ascii_digit)
							.collect();
						if let Ok(id) = digits.parse() {
							out.push((id, name.to_ascii_lowercase()));
						}
					}
				}
			}
		}
		let mut out = Vec::new();
		walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
		out
	}

	#[test]
	fn type_names_match_every_type_id_constant() {
		let declared = declared_type_ids();
		assert!(declared.len() >= 40, "found only {} TYPE_ID constants", declared.len());
		for (id, name) in &declared {
			let listed = TYPE_NAMES.iter().find(|(listed_id, _)| listed_id == id);
			assert_eq!(
				listed.map(|(_, listed_name)| *listed_name),
				Some(name.as_str()),
				"TYPE_ID_{} ({id}) is missing from or misnamed in TYPE_NAMES",
				name.to_ascii_uppercase(),
			);
		}
		for (id, name) in TYPE_NAMES {
			assert!(
				declared.iter().any(|(declared_id, _)| declared_id == id),
				"TYPE_NAMES lists {name} ({id}) but no TYPE_ID constant has that id"
			);
		}
	}
}
