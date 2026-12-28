use std::{
	fs, io,
	path::{Path, PathBuf},
	process::Command,
	sync::atomic::{AtomicU64, Ordering},
};

const PHASE_A_HELLO: &str = r#"
def add(a, b):
    return a + b

print("hello, world")
print(add(2, 3))
"#;

#[test]
fn run_executes_hello_fixture() {
	let fixture_dir = TempDir::new("pon-run-hello");
	let fixture_path = fixture_dir.path().join("hello.py");
	fs::write(&fixture_path, PHASE_A_HELLO).expect("write hello.py fixture");

	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&fixture_path)
		.output()
		.expect("run pon binary");

	assert!(
		output.status.success(),
		"pon run should exit successfully; status={:?}, stderr={}",
		output.status.code(),
		String::from_utf8_lossy(&output.stderr)
	);
	assert_eq!(output.stdout.as_slice(), b"hello, world\n5\n");
	assert_eq!(output.stderr.as_slice(), b"");
}

const LOCAL_SURVIVES_GC: &str = r#"
import gc, weakref

class O:
    def __init__(self):
        self.v = [1, 2, 3]

def collect_twice():
    junk = [[i] for i in range(3000)]
    gc.collect()
    junk = {i: str(i) for i in range(500)}
    gc.collect()

def unread_local():
    o = O()
    p = weakref.proxy(o)
    r = weakref.ref(o)
    collect_twice()
    return p.v, r() is not None

def list_held_only_by_a_local():
    objs = [O() for _ in range(3)]
    refs = [weakref.ref(o) for o in objs]
    collect_twice()
    return [r() is not None for r in refs]

print(unread_local())
print(list_held_only_by_a_local())
"#;

const CLOSURE_SURVIVES_GC: &str = r#"
import gc

def make():
    root = []
    root[:] = [root, root, None, None]
    def wrapper():
        nonlocal root
        return root
    return wrapper

wrapper = make()
for _ in range(3):
    gc.collect()
# Allocate same-sized lists so a wrongly freed slot would be reused.
junk = [[i] for i in range(20000)]
root = wrapper()
print(len(root), root[0] is root)
"#;

/// A value reachable only through a closure cell must survive collection
/// (the cells are boxes outside the GC heap, so the function tracer has to
/// report their contents). `functools.lru_cache` keeps its queue this way.
#[test]
fn run_keeps_closure_cell_values_alive_across_gc() {
	let fixture_dir = TempDir::new("pon-run-closure-gc");
	let fixture_path = fixture_dir.path().join("closure_gc.py");
	fs::write(&fixture_path, CLOSURE_SURVIVES_GC).expect("write closure_gc.py fixture");

	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&fixture_path)
		.output()
		.expect("run pon binary");

	assert!(
		output.status.success(),
		"pon run should exit successfully; status={:?}, stderr={}",
		output.status.code(),
		String::from_utf8_lossy(&output.stderr)
	);
	assert_eq!(String::from_utf8_lossy(&output.stdout), "4 True\n");
}

/// A local that nothing reads again must stay alive until its function
/// returns, as in CPython: a weak reference to it survives collections.
#[test]
fn run_keeps_unread_locals_alive_until_return() {
	let fixture_dir = TempDir::new("pon-run-local-gc");
	let fixture_path = fixture_dir.path().join("local_gc.py");
	fs::write(&fixture_path, LOCAL_SURVIVES_GC).expect("write local_gc.py fixture");

	// Collect at every allocation so the result does not depend on when the
	// collector happens to run; the unfixed build raises `ReferenceError` here.
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.env("PON_GC_STRESS", "1")
		.env("PON_GC_POISON", "1")
		.arg("run")
		.arg(&fixture_path)
		.output()
		.expect("run pon binary");

	assert!(
		output.status.success(),
		"pon run should exit successfully; status={:?}, stderr={}",
		output.status.code(),
		String::from_utf8_lossy(&output.stderr)
	);
	assert_eq!(String::from_utf8_lossy(&output.stdout), "([1, 2, 3], True)\n[True, True, True]\n");
}

/// Iterating a `str` allocates one iterator each time. They are GC objects, so
/// `PON_GC_STATS` counts them in the heap census and they are reclaimed once
/// unreferenced.
const STR_ITERATION_LOOP: &str = r#"import gc
text = "abc"
for _ in range(3000):
    for _ch in text:
        pass
gc.collect()
print("done")
"#;

fn run_with_gc_stats(prefix: &str, level: Option<&str>) -> std::process::Output {
	let dir = TempDir::new(prefix);
	let script = dir.path().join("loop.py");
	fs::write(&script, STR_ITERATION_LOOP).expect("write gc stats fixture");
	let mut command = Command::new(env!("CARGO_BIN_EXE_pon"));
	command.arg("run").arg(&script).env_remove("PON_GC_STATS");
	if let Some(level) = level {
		command.env("PON_GC_STATS", level);
	}
	command.output().expect("run pon with gc stats")
}

fn holders_of(report: &str, family: &str) -> Option<usize> {
	// The last report is the final `gc.collect()`; earlier ones may be
	// allocation-pressure collections that ran before the loop finished.
	report
		.lines()
		.rev()
		.find(|line| line.trim_start().starts_with(family) && line.contains("holders"))
		.and_then(|line| {
			line
				.split_whitespace()
				.skip_while(|word| *word != family)
				.nth(1)?
				.parse()
				.ok()
		})
}

#[test]
fn run_without_gc_stats_prints_no_diagnostics() {
	let output = run_with_gc_stats("pon-run-gc-stats-off", None);
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(output.stdout.as_slice(), b"done\n");
	assert!(!String::from_utf8_lossy(&output.stderr).contains("[pon-gc"));
}

#[test]
fn run_reports_str_iterator_holders_with_gc_stats() {
	let summary = run_with_gc_stats("pon-run-gc-stats-1", Some("1"));
	assert!(summary.status.success(), "{}", String::from_utf8_lossy(&summary.stderr));
	let text = String::from_utf8_lossy(&summary.stderr);
	let line = text
		.lines()
		.find(|line| line.starts_with("[pon-gc #"))
		.unwrap_or_else(|| panic!("no summary line in: {text}"));
	assert!(line.contains("heap ") && line.contains("root registries "), "{line}");
	// Level 1 never prints the family table.
	assert!(!text.contains("heap by type"), "{text}");

	let detail = run_with_gc_stats("pon-run-gc-stats-2", Some("2"));
	assert!(detail.status.success(), "{}", String::from_utf8_lossy(&detail.stderr));
	let text = String::from_utf8_lossy(&detail.stderr);
	assert!(text.contains("heap by type"), "{text}");
	// `str` iterators are GC allocations now: no leaked holder or registry
	// entry per iteration, and the census counts them by layout instead.
	assert!(
		holders_of(&text, "str_iterator").is_none(),
		"str iterators should no longer be registered leaked boxes: {text}"
	);
	let census = text
		.lines()
		.rev()
		.find(|line| line.trim_start().starts_with("PyStrIter"))
		.unwrap_or_else(|| panic!("no PyStrIter row in the heap census: {text}"));
	let objects: usize = census
		.split_whitespace()
		.nth(1)
		.and_then(|count| count.parse().ok())
		.unwrap_or_else(|| panic!("unreadable census row {census:?}"));
	assert!(objects >= 3000, "expected the iterators in the census, got {objects}: {text}");
}

const SHORT_LIVED_NATIVE_OBJECTS: &str = r#"import gc, itertools
from collections import deque
for i in range(4000):
    q = deque([[i], [i + 1]])
    it = iter(q)
    next(it)
    z = zip([i], map(str, [i]))
    c = itertools.chain([i], [i])
    a, b = itertools.tee([i])
    next(a)
gc.collect()
gc.collect()
gc.collect()
print("done")
"#;

/// The last report's census section: everything after the final
/// `[pon-gc #N] heap ...` line, up to the process line that follows it.
fn last_census(report: &str) -> &str {
	let start = report.rfind("] heap ").map_or(0, |at| at);
	&report[start..]
}

/// Objects counted for one layout in the last report. The census only lists
/// the top 12 types by bytes, so a layout that is absent has few or no live
/// objects.
fn census_objects(report: &str, name: &str) -> usize {
	last_census(report)
		.lines()
		.find(|line| line.split_whitespace().next() == Some(name))
		.and_then(|line| line.split_whitespace().nth(1)?.parse().ok())
		.unwrap_or(0)
}

/// Total heap objects in the last report's summary line.
fn last_heap_objects(report: &str) -> usize {
	last_census(report)
		.split_whitespace()
		.nth(2)
		.and_then(|count| count.parse().ok())
		.unwrap_or_else(|| panic!("no heap object count in: {report}"))
}

/// Functions cached in Rust statics are referenced by nothing the collector
/// can see. `int.from_bytes` used to be freed a few collections in, after
/// which calling it crashed or ran whatever reused its memory.
const CACHED_FUNCTIONS: &str = r#"import gc, sys

for _ in range(6):
    junk = [(lambda: i) for i in range(2000)]
    gc.collect()
    assert int.from_bytes(bytes([1, 2])) == 258
    assert bool.from_bytes(b"\x01") is True
    assert sys._jit.is_enabled() in (True, False)
print("ok")
"#;

#[test]
fn run_keeps_functions_cached_in_statics_alive_across_gc() {
	let dir = TempDir::new("pon-run-cached-functions");
	let script = dir.path().join("cached.py");
	fs::write(&script, CACHED_FUNCTIONS).expect("write cached-function fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.env("PON_GC_POISON", "1")
		.output()
		.expect("run pon cached functions");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(output.stdout.as_slice(), b"ok\n");
}

/// Every `for i in range(n)` creates a range and an iterator. They used to be
/// immortal leaked boxes, invisible to the heap census, so this watches the
/// process itself: once warm, more loops must not cost more memory.
#[cfg(target_os = "linux")]
const RANGE_LOOPS: &str = r#"import gc

def resident_kib():
    with open("/proc/self/status") as status:
        for line in status:
            if line.startswith("VmRSS:"):
                return int(line.split()[1])

def loops():
    total = 0
    for _ in range(10000):
        for i in range(3):
            total += i
    for _ in range(4):
        gc.collect()
    return total

assert [loops() for _ in range(4)] == [30000] * 4
before = resident_kib()
assert [loops() for _ in range(6)] == [30000] * 6
print(resident_kib() - before)
"#;

#[cfg(target_os = "linux")]
#[test]
fn run_reclaims_ranges_and_their_iterators() {
	let dir = TempDir::new("pon-run-reclaim-ranges");
	let script = dir.path().join("ranges.py");
	fs::write(&script, RANGE_LOOPS).expect("write range fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.output()
		.expect("run pon range loops");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	let stdout = String::from_utf8_lossy(&output.stdout);
	let growth: i64 = stdout.trim().parse().expect("growth in KiB");
	assert!(growth < 10 * 1024, "60,000 rounds of range loops kept {growth} KiB");
}

/// Literals, class patterns and class statements hand the runtime an array in
/// the compiled frame, outside its stack map. When a hook collected halfway,
/// the values not consumed yet were freed: wrong text, or a crash.
const LITERAL_HOOKS: &str = r#"import gc

def churn():
    junk = [("z%d" % i) * 2 for i in range(400)]
    gc.collect()

def dup(text):
    return text + "-" + text

class Hook:
    __match_args__ = ("first", "second", "third")
    def __init__(self, name): self.name = name
    def __hash__(self): churn(); return hash(self.name)
    def __eq__(self, other): churn(); return self is other
    def __format__(self, spec): churn(); return self.name + spec
    first = property(lambda self: (churn(), dup("1"))[1])
    second = property(lambda self: (churn(), dup("2"))[1])
    third = property(lambda self: (churn(), dup("3"))[1])

class Meta(type):
    def __new__(m, n, b, ns, **k): churn(); return super().__new__(m, n, b, ns)
    def __init__(c, n, b, ns, **k): churn(); c.keywords = k

for _ in range(3):
    text = f"{dup('a')}|{Hook('h')}|{dup('b')}|{Hook('i'):{dup('s')}}|{dup('c')}"
    assert text == "a-a|h|b-b|is-s|c-c", text
    d = {Hook("a"): dup("1"), dup("k"): dup("2"), Hook("b"): dup("3")}
    assert list(d.values()) == ["1-1", "2-2", "3-3"]
    assert [k if type(k) is str else k.name for k in d] == ["a", "k-k", "b"]
    s = {Hook("a"), dup("k"), Hook("b"), dup("l")}
    assert sorted(k if type(k) is str else k.name for k in s) == ["a", "b", "k-k", "l-l"]
    match Hook("m"):
        case Hook(a, b, third=c):
            assert (a, b, c) == ("1-1", "2-2", "3-3"), (a, b, c)
    class A(metaclass=Meta, p=dup("p"), q=dup("q")):
        pass
    churn()
    assert A.keywords == {"p": "p-p", "q": "q-q"}, A.keywords
print("ok")
"#;

#[test]
fn run_keeps_literal_operands_alive_while_hooks_collect() {
	let dir = TempDir::new("pon-run-literal-hooks");
	let script = dir.path().join("hooks.py");
	fs::write(&script, LITERAL_HOOKS).expect("write literal-hook fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.env("PON_GC_POISON", "1")
		.output()
		.expect("run pon literal hooks");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(output.stdout.as_slice(), b"ok\n");
}

/// Floats and complex numbers used to be immortal leaked boxes, one or more
/// per arithmetic operation.
#[cfg(target_os = "linux")]
const FLOAT_LOOPS: &str = r#"import gc

def resident_kib():
    with open("/proc/self/status") as status:
        for line in status:
            if line.startswith("VmRSS:"):
                return int(line.split()[1])

def loops():
    x = 0.5
    z = 1j
    for i in range(50000):
        x = x * 0.5 + 1.0
        z = z * 0.5 + x
    for _ in range(4):
        gc.collect()
    return x, z.imag

first = loops()
for _ in range(3):
    loops()
before = resident_kib()
for _ in range(6):
    assert loops() == first
print(resident_kib() - before)
"#;

#[cfg(target_os = "linux")]
#[test]
fn run_reclaims_floats_and_complex_numbers() {
	let dir = TempDir::new("pon-run-reclaim-floats");
	let script = dir.path().join("floats.py");
	fs::write(&script, FLOAT_LOOPS).expect("write float fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.output()
		.expect("run pon float loops");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	let stdout = String::from_utf8_lossy(&output.stdout);
	let growth: i64 = stdout.trim().parse().expect("growth in KiB");
	assert!(growth < 10 * 1024, "300,000 rounds of float arithmetic kept {growth} KiB");
}

/// `__del__` sees everything its object holds intact, may keep the object, and
/// may collect. Every holder dies together with older and newer values, with
/// and without a cycle.
const DEL_CONTENTS: &str = r#"
import gc

bad = []
ran = [0]
kept = []

class Child:
    def __init__(self, i):
        self.name = "child-%d" % i

class Pair(tuple):
    def __del__(self):
        if self != (1, b"pair"):
            bad.append("tuple subclass")

class Holder:
    def __init__(self, i, old):
        self.i = i
        self.old = old
        self.child = Child(i)
        self.text = "text-%d" % i
        self.data = b"data-%d" % i
        self.wide = (1 << 100) + i
        self.items = [i, {"key": b"item-%d" % i}, {i}]
        self.view = memoryview(self.data)

    def intact(self):
        i = self.i
        return (
            self.old == [b"old-%d" % i, "old"]
            and self.child.name == "child-%d" % i
            and self.text == "text-%d" % i
            and self.data == b"data-%d" % i
            and self.wide == (1 << 100) + i
            and self.items == [i, {"key": b"item-%d" % i}, {i}]
            and bytes(self.view) == b"data-%d" % i
        )

    def __del__(self):
        ran[0] += 1
        try:
            if not self.intact():
                bad.append(self.i)
        except Exception as error:
            bad.append(repr(error))
        if self.i % 10 == 0:
            kept.append(self)
        gc.collect()

def make(count):
    olds = [[b"old-%d" % i, "old"] for i in range(count)]
    gc.collect()
    gc.collect()
    for i in range(count):
        holder = Holder(i, olds[i])
        olds[i] = None
        if i % 2:
            holder.me = holder
        Pair((1, b"pair"))

make(100)
for _ in range(5):
    gc.collect()
first = ran[0]
print("ran", first >= 95, "bad", bad)
print("kept", len(kept) >= 9, all(holder.intact() for holder in kept))
kept.clear()
for _ in range(5):
    gc.collect()
print("once", ran[0] <= 100)
"#;

/// Bytes, wide integers, their iterators and memoryviews used to be immortal.
/// The large-payload loops never call `gc.collect()`: they check that memory
/// owned outside the GC heap counts towards the next automatic collection.
#[cfg(target_os = "linux")]
const BYTES_INT_LOOPS: &str = r#"import gc

def resident_kib():
    with open("/proc/self/status") as status:
        for line in status:
            if line.startswith("VmRSS:"):
                return int(line.split()[1])

def touch(value):
    return value

def small():
    for i in range(10000):
        touch(memoryview(b"abc" + b"def")[1:3])
        touch(iter(b"xyz"))
        touch((1 << 70) + i)
    for _ in range(4):
        gc.collect()

def large(make):
    for _ in range(300):
        touch(make())

loops = {
    "small": small,
    "bytes": lambda: large(lambda: b"ab" * 500 * 400),
    "str": lambda: large(lambda: "ab" * 500 * 400),
    "int": lambda: large(lambda: 1 << 3200000),
}
for name, loop in loops.items():
    for _ in range(3):
        loop()
    before = resident_kib()
    for _ in range(3):
        loop()
    print(name, resident_kib() - before)
"#;

#[test]
fn run_keeps_contents_intact_for_del() {
	let dir = TempDir::new("pon-run-del-contents");
	let script = dir.path().join("del.py");
	fs::write(&script, DEL_CONTENTS).expect("write __del__ fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.output()
		.expect("run pon __del__ fixture");
	let stderr = String::from_utf8_lossy(&output.stderr);
	assert!(output.status.success(), "{stderr}");
	assert_eq!(
		String::from_utf8_lossy(&output.stdout),
		"ran True bad []\nkept True True\nonce True\n",
		"{stderr}"
	);
}

#[cfg(target_os = "linux")]
#[test]
fn run_reclaims_bytes_wide_integers_and_large_payloads() {
	let dir = TempDir::new("pon-run-reclaim-bytes");
	let script = dir.path().join("bytes.py");
	fs::write(&script, BYTES_INT_LOOPS).expect("write bytes fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.output()
		.expect("run pon bytes loops");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	let stdout = String::from_utf8_lossy(&output.stdout);
	assert_eq!(stdout.lines().count(), 4, "{stdout}");
	for line in stdout.lines() {
		let (name, growth) = line.split_once(' ').expect("name and growth");
		let growth: i64 = growth.parse().expect("growth in KiB");
		// The payload loops allocate about 360 MB in the measured half.
		let limit = if name == "small" {
			10 * 1024
		} else {
			160 * 1024
		};
		assert!(growth < limit, "{name} loop kept {growth} KiB");
	}
}

/// Automatic collections ran only at calls, so a loop that makes none kept all
/// its garbage until it ended.
const LOOPS_WITHOUT_CALLS: &str = r#"
def grow():
    data = b""
    kept = []
    for i in range(20000):
        data += b"A"
        kept = [i, kept[0:1]]
        wide = (i + 1) << 80
    return data == b"A" * 20000 and kept == [19999, [19998]] and wide == 20000 << 80

print(grow())
"#;

#[test]
fn run_collects_in_loops_that_make_no_calls() {
	let dir = TempDir::new("pon-run-loop-gc");
	let script = dir.path().join("loops.py");
	fs::write(&script, LOOPS_WITHOUT_CALLS).expect("write loop fixture");
	let run = |settings: &[(&str, &str)]| {
		let output = Command::new(env!("CARGO_BIN_EXE_pon"))
			.arg("run")
			.arg(&script)
			.envs(settings.iter().copied())
			.output()
			.expect("run pon loop fixture");
		let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
		assert!(output.status.success(), "{stderr}");
		assert_eq!(String::from_utf8_lossy(&output.stdout), "True\n");
		stderr
	};
	// The loop allocates about 200 MB, and a collection is due every 64 MB.
	let stats = run(&[("PON_GC_STATS", "1")]);
	assert!(stats.contains("[pon-gc #2]"), "no collection ran during the loop: {stats}");
	run(&[("PON_GC_POISON", "1"), ("PON_GC_STRESS", "50")]);
}

/// A collection between a `raise` and its handler ran weakref callbacks, which
/// cleared the exception on its way up.
const CALLBACKS_DURING_EXCEPTIONS: &str = r#"
import threading, weakref

class Node: pass
def fail(): raise KeyError("kept")

lock = threading.RLock()
seen, kept = [], []
for _ in range(600):
    node = Node()
    node.me = node
    kept.append(weakref.ref(node, seen.append))
    del node
    try:
        with lock:
            fail()
    except KeyError as error:
        assert error.args == ("kept",)
print(len(seen) > 0)
"#;

#[test]
fn run_keeps_exceptions_during_collections() {
	let dir = TempDir::new("pon-run-exception-gc");
	let script = dir.path().join("callbacks.py");
	fs::write(&script, CALLBACKS_DURING_EXCEPTIONS).expect("write callback fixture");
	for period in ["5", "7", "11"] {
		let output = Command::new(env!("CARGO_BIN_EXE_pon"))
			.arg("run")
			.arg(&script)
			.env("PON_GC_STRESS", period)
			.output()
			.expect("run pon callback fixture");
		assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
		assert_eq!(String::from_utf8_lossy(&output.stdout), "True\n");
	}
}

/// Threads could change one deque at once and corrupt it, and a comparison that
/// changed the deque being searched left the search on freed memory.
#[test]
fn a_deque_survives_threads_and_changes_during_searches() {
	let source = r#"
import functools, gc, itertools, math, queue, threading, time
from collections import deque

def run(*functions):
    failed = []
    def guard(function):
        try:
            function()
        except BaseException as error:
            failed.append(error)
    threads = [threading.Thread(target=guard, args=(f,)) for f in functions]
    for thread in threads: thread.start()
    for thread in threads: thread.join()
    if failed: raise failed[0]

# No item is lost or made up.
shared = deque()
def add(base):
    for i in range(base, base + 1500):
        (shared.append if i % 2 else shared.appendleft)(i)
run(*[lambda base=base: add(base) for base in range(0, 6000, 1500)])
assert sorted(shared) == list(range(6000))

taken = [[], [], []]
def take(into, source=shared):
    try:
        while True:
            into.append(source.popleft() if len(into) % 2 else source.pop())
    except IndexError:
        pass
run(*[lambda into=into: take(into) for into in taken])
assert sorted(sum(taken, [])) == list(range(6000)) and not shared

# Every other operation, against threads that change the deque.
busy = deque(range(50), 80)
stop = threading.Event()
def change():
    for i in range(300):
        busy.append(i); busy.rotate(3); busy.extend((i, i)); busy.extendleft([i])
        for remove in (busy.popleft, busy.pop):
            try:
                remove()
            except IndexError:
                pass
        if i % 100 == 0: busy.clear()
    stop.set()
def look():
    while not stop.is_set():
        assert len(busy) <= 80 and len(busy.copy()) <= 80
        repr(busy)
        # Another thread's changes never make these fail.
        assert -1 not in busy and busy.count(-1) == 0 and busy != deque([-1])
        for whole in (list, sorted, deque, sum, set, [].extend, set().update, set().union,
                      math.fsum, itertools.product, lambda d: functools.reduce(max, d, 0)):
            whole(busy)
        for search in (busy.index, busy.remove):
            try:
                search(-1)
                assert False, "found"
            except ValueError:
                pass
        try:
            for item in busy: pass
        except RuntimeError as error:
            assert "mutated" in str(error)
def collect():
    while not stop.is_set():
        gc.collect()
        time.sleep(0.02)
run(change, change, look, collect)

simple = queue.SimpleQueue()
got = []
run(*[lambda: [simple.put(i) for i in range(500)]] * 2, *[lambda: got.extend([simple.get() for _ in range(500)])] * 2)
assert sorted(got) == sorted(list(range(500)) * 2)

# A comparison that changes the deque.
class Changes:
    def __init__(self, how, result): self.how, self.result = how, result
    def __eq__(self, other):
        self.how(d)
        return self.result
def outcome(action):
    try:
        return action()
    except Exception as error:
        return type(error).__name__
def grow(d): d.extend([0] * 2000)
results = []
for how in (grow, lambda d: d.clear()):
    for result in (False, True):
        for action in (lambda: d.count(1), lambda: d.index(1), lambda: d.remove(1), lambda: 1 in d):
            d = deque([Changes(how, result), 5, 6])
            results.append(outcome(action))
missed, found = ["RuntimeError", "RuntimeError", "IndexError", "RuntimeError"], ["RuntimeError", 0, "IndexError", True]
assert results == (missed + found) * 2, results

d = deque([1, 2, 3])
for change in (lambda: d.append(4), d.popleft, lambda: d.rotate(1), d.clear):
    for start in (iter, reversed):
        d.extend([1, 2, 3])
        walk = start(d)
        next(walk)
        change()
        assert outcome(lambda: next(walk)) == "RuntimeError"

d = deque(range(5))
for walk, expected in ((iter(d), [0, 1, 2, 3, 4]), (reversed(d), [4, 3, 2, 1, 0])):
    make = type(walk)
    assert list(make(d)) == expected and list(make(d, 2)) == expected[2:]
    assert list(make(d, 9)) == [] and list(make(d, -1)) == expected
    assert outcome(lambda: make([1])) == outcome(make) == "TypeError"

d = deque([1])
walk = reversed(d)
d.extend(walk)
assert d == deque([1, 1]) and next(walk, "end") == "end"
d = deque(maxlen=0)
walk = iter(d)
d.extend([1])
d.extend(deque([1]))
d.extendleft(deque([1]))
assert next(walk, "end") == "end"

# The collector sees items while a deque is being filled.
def items():
    for i in range(400):
        [[j] for j in range(5)]
        yield [i, str(i) * 3]
    raise KeyError
kept = deque()
assert outcome(lambda: kept.extend(items())) == "KeyError"
assert [item for item in kept] == [[i, str(i) * 3] for i in range(400)]
d = deque([1, 2, 3], 4)
d.extend(d)
assert d == deque([3, 1, 2, 3]) and deque(iter(range(10)), 0) == deque()
"#;
	assert_script_passes("pon-deque", source);
	let dir = TempDir::new("pon-deque-gc");
	let script = dir.path().join("deque.py");
	fs::write(&script, source).expect("write deque fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.env("PON_GC_POISON", "1")
		.env("PON_GC_STRESS", "200")
		.output()
		.expect("run pon deque fixture");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

/// `+=` and `*=` made a new object, so other references kept the old value.
/// Growing a viewed buffer freed the memory its memoryview pointed at.
const INPLACE_BUFFERS: &str = r#"
from array import array

for make, more in ((lambda: bytearray(b"ab"), b"c"), (lambda: [1, 2], (3,))):
    value = alias = make()
    value += more
    value *= 2
    print(value is alias, alias)
    value *= 0
    print(value is alias, alias)

for make in (lambda: bytearray(b"0123456789abcdef"), lambda: array("B", b"0123456789abcdef")):
    for grow in (
        lambda b: b.append(1),
        lambda b: b.extend(bytearray(b"x" * 5000)),
    ):
        buffer = make()
        view = memoryview(buffer)
        grow(buffer)
        junk = [bytearray(b"!" * 16) for _ in range(50)]
        assert bytes(view) == b"0123456789abcdef", bytes(view)

buffer = bytearray(b"0123456789abcdef")
view = memoryview(buffer)
del buffer[::2]
buffer.extend(b"ABCDEFGH")
print(bytes(view))

for bad in (lambda: b"a" + 1, lambda: bytearray(b"a") + "s"):
    try:
        bad()
    except TypeError as error:
        print(error)
"#;

#[test]
fn run_changes_buffers_in_place_without_invalidating_views() {
	let dir = TempDir::new("pon-run-inplace-buffers");
	let script = dir.path().join("inplace.py");
	fs::write(&script, INPLACE_BUFFERS).expect("write in-place buffer fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.output()
		.expect("run pon in-place buffers");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(
		String::from_utf8_lossy(&output.stdout),
		"True bytearray(b'abcabc')\nTrue bytearray(b'')\nTrue [1, 2, 3, 1, 2, 3]\nTrue \
		 []\nb'13579bdfABCDEFGH'\ncan't concat int to bytes\ncan't concat str to bytearray\n"
	);
}

/// `FileIO` had no constructor: calling it made a generic object whose
/// `close()` wrote past its end.
const FILE_IO: &str = r#"
import gc, io, sys

path = sys.argv[1]
f = io.FileIO(path, "w")
print(f.mode, f.write(b"hello"))
f.close()
for _ in range(300):
    io.FileIO(path).close()
gc.collect()
gc.collect()
with io.FileIO(file=path, mode="r+") as f:
    print(f.mode, f.readall(), f.readable(), f.writable())
print(io.BufferedReader(io.FileIO(path)).read())
for args in ((path, "x"), (path, "rt"), ()):
    try:
        io.FileIO(*args)
    except (OSError, ValueError, TypeError) as error:
        print(type(error).__name__)
"#;

#[test]
fn run_constructs_file_io_objects() {
	let dir = TempDir::new("pon-run-file-io");
	let script = dir.path().join("file_io.py");
	fs::write(&script, FILE_IO).expect("write FileIO fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.arg(dir.path().join("data"))
		.output()
		.expect("run pon FileIO");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(
		String::from_utf8_lossy(&output.stdout),
		"wb 5\nrb+ b'hello' True True\nb'hello'\nFileExistsError\nValueError\nTypeError\n"
	);
}

/// Bytearrays, arrays and in-memory streams used to be immortal leaked boxes.
#[cfg(target_os = "linux")]
const BUFFER_LOOPS: &str = r#"import array, gc, io

def resident_kib():
    with open("/proc/self/status") as status:
        for line in status:
            if line.startswith("VmRSS:"):
                return int(line.split()[1])

def loops():
    for i in range(100):
        bytearray(b"x" * 1000000)
        grown = bytearray()
        grown.extend(b"y" * 1000000)
        array.array("b", b"z" * 1000000)
        stream = io.BytesIO()
        stream.write(b"w" * 1000000)
        text = io.StringIO()
        text.write("v" * 250000)
    for i in range(5000):
        iter(array.array("b", b"ab")), io.BytesIO(b"ab"), io.StringIO("ab")

loops()
gc.collect()
gc.collect()
before = resident_kib()
loops()
gc.collect()
gc.collect()
grew = resident_kib() - before
view = memoryview(bytearray(b"kept alive"))[5:]
gc.collect()
gc.collect()
print("reclaimed" if grew < 131072 else "grew %d KiB" % grew, bytes(view))
"#;

#[cfg(target_os = "linux")]
#[test]
fn run_reclaims_bytearrays_arrays_and_memory_streams() {
	let dir = TempDir::new("pon-run-buffer-loops");
	let script = dir.path().join("buffers.py");
	fs::write(&script, BUFFER_LOOPS).expect("write buffer loop fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.output()
		.expect("run pon buffer loops");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(String::from_utf8_lossy(&output.stdout), "reclaimed b'alive'\n");
}

/// Nothing kept a weak reference's callback alive, so a lambda was gone by the
/// time its referent died. `BytesIO` subclasses have their own native layout.
const WEAKREF_CALLBACKS: &str = r#"
import gc, io, weakref

class Plain:
    pass

class Stream(io.BytesIO):
    pass

log = []

def watch(make):
    objects = [make() for _ in range(50)]
    refs = [weakref.ref(o, lambda r, i=i: log.append(i)) for i, o in enumerate(objects)]
    for _ in range(3):
        gc.collect()
    [lambda: i for i in range(500)]
    return refs

def churn(depth):
    if depth:
        churn(depth - 1)

for make in (Plain, Stream):
    log.clear()
    refs = watch(make)
    churn(50)
    for _ in range(4):
        gc.collect()
    dead = sum(r() is None for r in refs)
    print(dead >= 45, len(log) == dead)
"#;

#[test]
fn run_calls_weakref_callbacks_that_nothing_else_holds() {
	let dir = TempDir::new("pon-run-weakref-callbacks");
	let script = dir.path().join("callbacks.py");
	fs::write(&script, WEAKREF_CALLBACKS).expect("write weakref callback fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.env("PON_GC_POISON", "1")
		.output()
		.expect("run pon weakref callbacks");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(String::from_utf8_lossy(&output.stdout), "True True\nTrue True\n");
}

/// Deques and native iterators are GC allocations: thousands of short-lived
/// ones must not stay in the heap (they used to be immortal leaked boxes that
/// were pinned, with everything they referenced, for the life of the process).
#[test]
fn run_reclaims_short_lived_deques_and_iterators() {
	let dir = TempDir::new("pon-run-reclaim-native");
	let script = dir.path().join("reclaim.py");
	fs::write(&script, SHORT_LIVED_NATIVE_OBJECTS).expect("write reclaim fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.env("PON_GC_STATS", "2")
		.output()
		.expect("run pon with gc stats");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(output.stdout.as_slice(), b"done\n");
	let text = String::from_utf8_lossy(&output.stderr);
	for layout in ["deque", "deque_iter", "PyItertoolsChain", "PyItertoolsTee"] {
		// A stale conservative pointer can keep a handful alive; thousands
		// would mean they are immortal again.
		let live = census_objects(&text, layout);
		assert!(live < 500, "{live} {layout} objects survived three collections: {text}");
	}
	// The two finalizing cycles free the 4000 iterations' worth of objects.
	let heap = last_heap_objects(&text);
	assert!(heap < 40_000, "{heap} objects left in the heap after three collections: {text}");
	assert!(
		holders_of(&text, "itertools").is_none() && holders_of(&text, "lazy_iter").is_none(),
		"native iterators should not register leaked holders: {text}"
	);
}

const FRAME_HELD_CELL_SURVIVES_GC: &str = r#"
import gc

def f():
    x = []
    x[:] = [1, 2, 3, 4]
    for _ in range(3):
        gc.collect()
    # Same-sized lists, so a wrongly freed slot would be reused.
    junk = [[i] for i in range(20000)]
    # The inner function does not exist during the collections above: `x` is
    # held only by the cell the running frame owns.
    def g():
        return x
    return g()

print(f())
"#;

/// A value reachable only through a cell owned by a running frame must survive
/// collection (cells are GC allocations, so the stack scan finds them).
#[test]
fn run_keeps_frame_held_closure_cell_values_alive_across_gc() {
	let fixture_dir = TempDir::new("pon-run-frame-cell-gc");
	let fixture_path = fixture_dir.path().join("frame_cell_gc.py");
	fs::write(&fixture_path, FRAME_HELD_CELL_SURVIVES_GC).expect("write frame_cell_gc.py fixture");

	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&fixture_path)
		.output()
		.expect("run pon binary");

	assert!(
		output.status.success(),
		"pon run should exit successfully; status={:?}, stderr={}",
		output.status.code(),
		String::from_utf8_lossy(&output.stderr)
	);
	assert_eq!(String::from_utf8_lossy(&output.stdout), "[1, 2, 3, 4]\n");
}

/// A temporary bound builtin method (`out.append`), a `property` and the
/// `classmethod`/`staticmethod` carriers hold GC objects only through their own
/// fields. They are GC allocations with trace functions, so a collection that
/// runs while one is a temporary (here inside the argument `work(k)`) must not
/// sweep what it wraps.
const DESCRIPTORS_SURVIVE_GC: &str = r#"import gc

def work(n):
    box = [1, 2, 3, 4]

    def get():
        return box

    total = 0
    for i in range(200):
        total += i * 3 - (i >> 1)
        if i % 50 == 0:
            junk = [[j] for j in range(20)]
            gc.collect()
    return total, get()

class C:
    @staticmethod
    def s(x):
        return [x, x]

    @classmethod
    def c(cls, x):
        return (cls.__name__, x)

    @property
    def p(self):
        return [7, 8]

out = []
for k in range(3):
    out.append(work(k))
print(out)
print(C.s(3), C.c(4), C().p)
"#;

#[test]
fn run_keeps_bound_methods_and_descriptors_alive_across_gc() {
	let fixture_dir = TempDir::new("pon-run-descriptor-gc");
	let fixture_path = fixture_dir.path().join("descriptor_gc.py");
	fs::write(&fixture_path, DESCRIPTORS_SURVIVE_GC).expect("write descriptor_gc.py fixture");

	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&fixture_path)
		.output()
		.expect("run pon binary");

	assert!(
		output.status.success(),
		"pon run should exit successfully; status={:?}, stderr={}",
		output.status.code(),
		String::from_utf8_lossy(&output.stderr)
	);
	assert_eq!(
		String::from_utf8_lossy(&output.stdout),
		"[(49800, [1, 2, 3, 4]), (49800, [1, 2, 3, 4]), (49800, [1, 2, 3, 4])]\n[3, 3] ('C', 4) [7, \
		 8]\n"
	);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn run_sysconf_accepts_native_names_and_checked_integers() {
	let fixture_dir = TempDir::new("pon-run-sysconf");
	let script = fixture_dir.path().join("sysconf.py");
	fs::write(
		&script,
		r#"import os
for name in ("SC_IOV_MAX", "SC_PAGESIZE", "SC_PAGE_SIZE", "SC_CLK_TCK"):
    print(os.sysconf(name) == os.sysconf(os.sysconf_names[name]))
class Selector:
    def __index__(self):
        return os.sysconf_names["SC_IOV_MAX"]
print(os.sysconf("SC_IOV_MAX") == os.sysconf(Selector()))
print(os.sysconf("SC_PAGE_SIZE") == os.sysconf("SC_PAGESIZE"))
for key in ("SC_NOT_A_REAL_KEY", None, 2**32, 2**80, -1):
    try:
        os.sysconf(key)
    except Exception as exc:
        print(type(exc).__name__)
        if isinstance(exc, OSError):
            import errno
            assert exc.errno == errno.EINVAL
print(os.sysconf("SC_AIO_MAX") == os.sysconf(os.sysconf_names["SC_AIO_MAX"]))
fd = os.open(".", os.O_RDONLY)
try:
    for name in ("PC_NAME_MAX", "PC_PATH_MAX", "PC_PIPE_BUF"):
        value = os.pathconf(".", name)
        assert value == os.fpathconf(fd, name)
        assert value == os.pathconf(fd, os.pathconf_names[name])
    import sys
    if sys.platform == "linux":
        assert os.pathconf_names["PC_NAME_MAX"] == 3
        assert os.pathconf_names["PC_PATH_MAX"] == 4
    try:
        os.fpathconf(fd, "PC_UNKNOWN")
    except ValueError:
        pass
    else:
        raise AssertionError("unknown pathconf name accepted")
finally:
    os.close(fd)
"#,
	)
	.expect("write sysconf fixture");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(script)
		.output()
		.expect("run sysconf fixture");
	assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
	assert_eq!(
		output.stdout.as_slice(),
		b"True\nTrue\nTrue\nTrue\nTrue\nTrue\nValueError\nTypeError\nOverflowError\nOverflowError\nOSError\nTrue\n"
	);
}

/// pon's build-time config module (`_sysconfigdata__<platform>_`, the
/// generated-at-build-time module CPython's `sysconfig._init_posix` imports)
/// is served by the curated native registry.  This pins the CT test.support
/// ladder step: `sysconfig.get_config_var('CFLAGS')` must return a str
/// instead of raising ModuleNotFoundError out of `get_config_vars()`.
#[test]
fn run_serves_sysconfig_build_time_config() {
	let fixture_dir = TempDir::new("pon-run-sysconfig");
	let fixture_path = fixture_dir.path().join("sysconfig_probe.py");
	fs::write(
		&fixture_path,
		r#"import sysconfig
cflags = sysconfig.get_config_var('CFLAGS')
print(type(cflags).__name__)
print(repr(cflags))
print(repr(sysconfig.get_config_var('Py_GIL_DISABLED')))
print(repr(sysconfig.get_config_var('no_such_var_probe')))
"#,
	)
	.expect("write sysconfig_probe.py fixture");

	let stdlib =
		Path::new(env!("CARGO_MANIFEST_DIR")).join("../pon-conformance/vendor/cpython-3.14/Lib");
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&fixture_path)
		.env("PON_STDLIB_PATH", &stdlib)
		.env("PONPATH", &stdlib)
		.output()
		.expect("run pon binary");

	assert!(
		output.status.success(),
		"sysconfig probe should exit successfully; status={:?}, stderr={}",
		output.status.code(),
		String::from_utf8_lossy(&output.stderr)
	);
	let stdout = String::from_utf8_lossy(&output.stdout);
	let lines = stdout.lines().collect::<Vec<_>>();
	assert_eq!(lines.len(), 4, "unexpected sysconfig probe output: {stdout}");
	assert_eq!(lines[0], "str");
	assert!(
		lines[1].starts_with('\'') && lines[1].ends_with('\''),
		"CFLAGS repr should be a Python string repr: {stdout}"
	);
	assert_eq!(lines[2], "1", "pon reports Py_GIL_DISABLED=1 (no-GIL runtime)");
	assert_eq!(lines[3], "None");
}

#[test]
fn run_exposes_pon_debug_module() {
	let fixture_dir = TempDir::new("pon-run-debug-module");
	let fixture_path = fixture_dir.path().join("debug_module.py");
	fs::write(
		&fixture_path,
		r#"import pon

def add(a, b):
    total = a + b
    return total

class Accumulator:
    def method(self, value):
        total = value + 1
        return total

def shaped(a, b=2, *args, c=3, **kw):
    return a + b + c + len(args) + len(kw)

def known_tier(value):
    return (
        type(value) is str
        and (
            value == "tier0"
            or value == "queued"
            or value == "tier1"
            or value == "deferred"
            or value == "disabled"
        )
    )

def non_negative_int(value):
    return type(value) is int and value >= 0

def optional_non_negative_int(value):
    return value is None or non_negative_int(value)

def known_tier_state(value):
    return type(value) is int and 0 <= value <= 4

def core_state_ok(state, expected_name, expected_positional_arity):
    return (
        type(state) is dict
        and state["name"] == expected_name
        and state["arity"] == expected_positional_arity
        and known_tier(state["tier"])
        and known_tier_state(state["tier_state"])
        and non_negative_int(state["hotness"])
        and non_negative_int(state["loop_hotness"])
        and non_negative_int(state["deopt_count"])
        and non_negative_int(state["tier_epoch"])
        and type(state["osr_installed"]) is bool
        and optional_non_negative_int(state["osr_loop_header"])
        and type(state["has_metadata"]) is bool
    )

def metadata_ok(
    state,
    expected_positional_arity,
    expected_keyword_only,
    expected_has_varargs,
    expected_has_varkw,
    expected_default_count,
    expected_kwdefault_count,
    expected_closure_count,
):
    return (
        state["has_metadata"] is True
        and non_negative_int(state["n_locals"])
        and state["n_locals"] >= expected_positional_arity + expected_keyword_only
        and non_negative_int(state["flags"])
        and state["positional_arity"] == expected_positional_arity
        and state["positional_only"] == 0
        and state["positional_or_keyword"] == expected_positional_arity
        and state["keyword_only"] == expected_keyword_only
        and state["has_varargs"] is expected_has_varargs
        and state["has_varkw"] is expected_has_varkw
        and state["default_count"] == expected_default_count
        and state["kwdefault_count"] == expected_kwdefault_count
        and state["closure_count"] == expected_closure_count
    )

ir = pon.ir(add)
clif = pon.clif(add)
asm = pon.asm(add)
print("IR_OK", "add(a, b)" in ir and "block0:" in ir and "BinaryOp" in ir and "return v" in ir)
print("CLIF_OK", "function u0:" in clif)
print("ASM_OK", len(asm) > 0 and "block0:" in asm)

add_tier = pon.tier(add)
add_state = pon.state(add)
print("TIER_OK", known_tier(add_tier) and add_tier == add_state["tier"])
print("STATE_OK", core_state_ok(add_state, "add", 2) and metadata_ok(add_state, 2, 0, False, False, 0, 0, 0))

bound_method = Accumulator().method
method_ir = pon.ir(bound_method)
print("METHOD_IR_OK", "method(self, value)" in method_ir and "BinaryOp" in method_ir)
method_tier = pon.tier(bound_method)
method_state = pon.state(bound_method)
print("METHOD_TIER_OK", known_tier(method_tier) and method_tier == method_state["tier"])
print("METHOD_STATE_OK", core_state_ok(method_state, "method", 2) and metadata_ok(method_state, 2, 0, False, False, 0, 0, 0))

shaped_tier = pon.tier(shaped)
shaped_state = pon.state(shaped)
print("SHAPED_TIER_OK", known_tier(shaped_tier) and shaped_tier == shaped_state["tier"])
print("SHAPED_STATE_OK", core_state_ok(shaped_state, "shaped", 2) and metadata_ok(shaped_state, 2, 1, True, True, 1, 1, 0))

try:
    pon.ir(1)
except TypeError as exc:
    print("TYPE_ERROR_OK", "expected a Python function, got int" in str(exc))
else:
    print("TYPE_ERROR_OK", False)

try:
    pon.asm(len)
except ValueError as exc:
    print("VALUE_ERROR_OK", "was not compiled by the pon JIT" in str(exc))
else:
    print("VALUE_ERROR_OK", False)
"#,
	)
	.expect("write debug_module.py fixture");

	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&fixture_path)
		.output()
		.expect("run pon binary");

	assert!(
		output.status.success(),
		"debug module probe should exit successfully; status={:?}, stderr={}",
		output.status.code(),
		String::from_utf8_lossy(&output.stderr)
	);
	assert_eq!(output.stderr.as_slice(), b"");
	let stdout = String::from_utf8_lossy(&output.stdout);
	let lines = stdout.lines().collect::<Vec<_>>();
	assert_eq!(
		lines.as_slice(),
		&[
			"IR_OK True",
			"CLIF_OK True",
			"ASM_OK True",
			"TIER_OK True",
			"STATE_OK True",
			"METHOD_IR_OK True",
			"METHOD_TIER_OK True",
			"METHOD_STATE_OK True",
			"SHAPED_TIER_OK True",
			"SHAPED_STATE_OK True",
			"TYPE_ERROR_OK True",
			"VALUE_ERROR_OK True",
		],
		"unexpected debug module output: {stdout}"
	);
}

struct TempDir {
	path: PathBuf,
}

impl TempDir {
	fn new(prefix: &str) -> Self {
		static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

		for _ in 0..1000 {
			let suffix = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
			let path = std::env::temp_dir().join(format!("{prefix}-{}-{suffix}", std::process::id()));

			match fs::create_dir(&path) {
				Ok(()) => return Self { path },
				Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
				Err(err) => panic!("create test fixture directory {path:?}: {err}"),
			}
		}

		panic!("could not create a unique temporary directory for {prefix}");
	}

	fn path(&self) -> &Path {
		&self.path
	}
}

impl Drop for TempDir {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.path);
	}
}

#[cfg(unix)]
#[test]
fn surrogateescape_preserves_bytes_and_distinct_filenames() {
	let dir = TempDir::new("pon-surrogateescape");
	let script = dir.path().join("check.py");
	let other = dir.path().join("file-�");
	fs::write(&other, b"original").unwrap();
	fs::write(
		&script,
		r#"
import os
import _codecs
raw = bytes([97, 195, 169, 255, 128, 237, 178, 128, 226, 130])
s = raw.decode("utf-8", "surrogateescape")
all_bytes = bytes(range(256))
assert all_bytes.decode(errors="surrogateescape").encode(errors="surrogateescape") == all_bytes
assert os.fsencode(os.fsdecode(all_bytes)) == all_bytes
assert [ord(c) for c in s] == [97, 233, 56575, 56448, 56557, 56498, 56448, 56546, 56450]
assert s.encode("utf8", "surrogateescape") == raw
assert os.fsencode(os.fsdecode(raw)) == raw
assert _codecs.utf_8_decode(raw, "surrogateescape", False) == (s[:-2], 8)
assert _codecs.utf_8_encode(s, "surrogateescape") == (raw, 9)
assert raw.decode("ascii", "surrogateescape").encode("ascii", "surrogateescape") == raw
assert repr(s[2]) == "'\\udcff'"
assert s[2] == chr(0xdcff)
assert len({s[2], s[3], "�"}) == 3
assert os.fsencode("".join([s[2], s[3]])) == bytes([255, 128])
assert os.fsencode(s[2:4][::-1]) == bytes([128, 255])
try:
    s.encode()
except UnicodeEncodeError:
    pass
else:
    raise AssertionError("strict encoding accepted a surrogate")
path = "file-" + s[2]
f = open(path, "wb", 0)
assert f.name == path
f.write(b"exact")
f.close()
assert os.stat(path).st_size == 5
assert path in os.listdir(".")
assert os.fsencode(path) in os.listdir(b".")
dir_fd = os.open(".", os.O_RDONLY)
try:
    by_fd = os.listdir(dir_fd)
    assert path in by_fd
    assert all(type(name) is str for name in by_fd)
    assert sorted(by_fd) == sorted(os.listdir("."))
    assert sorted(os.listdir(dir_fd)) == sorted(by_fd)
finally:
    os.close(dir_fd)
with open(os.fsencode(path), "rb", 0) as raw_file:
    assert raw_file.name == os.fsencode(path)
assert path in [e.name for e in os.scandir(".")]
assert path in next(os.walk("."))[2]
assert os.fsencode(path) in next(os.walk(b"."))[2]
assert os.fsencode(path) in [e.name for e in os.scandir(b".")]
bad = s[2]
mixed = " a" + bad + "/� "
assert mixed.strip() == "a" + bad + "/�"
assert mixed.split("/") == [" a" + bad, "� "]
assert mixed.rsplit(bad) == [" a", "/� "]
assert mixed.splitlines() == [mixed]
assert mixed.partition("/") == (" a" + bad, "/", "� ")
assert mixed.replace("�", "z") == " a" + bad + "/z "
assert mixed.find("�") == 4
assert mixed.find(bad) == 2
assert bad.startswith(("�", bad))
assert not "�".endswith((bad,))
assert mixed.endswith("� ")
assert mixed.lstrip().rstrip() == mixed.strip()
assert mixed.startswith(" a" + bad)
assert not mixed.startswith(" a�")
assert mixed.upper().lower() == mixed
assert f"<{bad}>" == "<" + bad + ">"
assert "{}".format(bad) == bad
assert format(bad) == bad
try:
    ("literal " + bad).format()
except ValueError:
    pass
else:
    raise AssertionError("lossy format fallback")
try:
    bad.encode("utf-16", "replace")
except UnicodeEncodeError:
    pass
else:
    raise AssertionError("unsupported stateful codec accepted a surrogate")
assert "%s" % bad == bad
with open("out", "w", errors="surrogateescape") as out:
    out.write(mixed)
    print(bad, file=out)
with open("out", "rb") as inp:
    assert inp.read() == os.fsencode(mixed + bad + "\n")
with open("out", errors="surrogateescape") as inp:
    assert inp.readline(3) == mixed[:3]
    assert inp.read() == mixed[3:] + bad + "\n"
with open("out", errors="surrogateescape") as inp:
    assert inp.read() == mixed + bad + "\n"
try:
    with open("out", "w") as out:
        out.write(bad)
except UnicodeEncodeError:
    pass
else:
    raise AssertionError("strict write accepted surrogate")
fd = os.open(path, os.O_RDONLY)
assert os.read(fd, 5) == b"exact"
os.close(fd)
os.unlink(path)
print("ok")
"#,
	)
	.unwrap();
	let result = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(script)
		.current_dir(dir.path())
		.output()
		.unwrap();
	assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
	assert_eq!(result.stdout, b"ok\n");
	assert_eq!(fs::read(other).unwrap(), b"original");
}

/// Runs `source` with pon in a fresh directory and requires a clean exit.
#[cfg(unix)]
fn assert_script_passes(tag: &str, source: &str) {
	assert_script_passes_with(tag, source, &[]);
}

fn assert_script_passes_with(tag: &str, source: &str, variables: &[(&str, &str)]) {
	let dir = TempDir::new(tag);
	let script = dir.path().join("check.py");
	fs::write(&script, source).unwrap();
	let output = Command::new(env!("CARGO_BIN_EXE_pon"))
		.arg("run")
		.arg(&script)
		.current_dir(dir.path())
		.envs(variables.iter().copied())
		.output()
		.unwrap();
	assert!(
		output.status.success(),
		"status: {:?}\nstdout: {}\nstderr: {}",
		output.status,
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr)
	);
}

#[test]
fn weak_references_to_dead_objects_are_cleared_first() {
	let source = r#"
import gc, os, sys, weakref

stress = "PON_GC_STRESS" in os.environ
class Plain:
    def __init__(self, n): self.n = n
class Table(dict): pass
class Items(list): pass
class Slotted:
    __slots__ = ("n", "__weakref__")
    def __init__(self, n): self.n = n
def function(n):
    def inner(): return n
    return inner
makers = [Plain, lambda n: Table({n: [n]}), lambda n: Items([n, [n]]), Slotted, function]

def whole(value):
    if isinstance(value, Table): return [[n] for n in value] == list(value.values()) != []
    if isinstance(value, Items): return value[1] == [value[0]]
    return isinstance(value() if callable(value) else value.n, int)

def clear_stack(n):
    if n: a = b = c = d = None; return clear_stack(n - 1)

kept, seen = [], []
class Reader:
    def __init__(self, ref): self.ref = ref
    def __del__(self):
        seen.append("del")
        kept.append(self.ref())
class Ref(weakref.ref):
    __slots__ = ("key",)

def by_del(make):
    for n in range(40):
        value = make(n)
        reader = Reader(weakref.ref(value))
        reader.cycle = reader
def by_callback(make):
    for n in range(40):
        first, second = make(n), make(n)
        other = weakref.ref(second)
        def called(ref, other=other): seen.append("callback"); kept.append(other()); kept.append(ref())
        refs.append(weakref.ref(first, called))
def by_subclass(make):
    for n in range(40):
        first, second = make(n), make(n)
        other = weakref.ref(second)
        def called(ref, other=other): seen.append(ref.key); kept.append(other()); kept.append(ref())
        ref = Ref(first, called); ref.key = "key"; refs.append(ref)

for make in makers:
    for case, name in ((by_del, "del"), (by_callback, "callback"), (by_subclass, "key")):
        refs = []
        seen.clear()
        case(make)
        [0] * 1000
        for _ in range(4): gc.collect()
        assert seen.count(name) >= 38, (case, seen)
        # Under stress a collection can come while a value is still in use.
        assert stress or all(value is None for value in kept), (case, make)
        for _ in range(3): gc.collect()
        for value in kept: assert value is None or whole(value), (case, make)
        kept.clear()

# What a `__del__` holds itself is still whole, and so is what it saves.
class Owner:
    def __init__(self, n): self.child = Plain(n); self.ref = weakref.ref(self.child); self.n = n
    def __del__(self): kept.append((self.n, self.child, self.ref()))
def owners():
    for n in range(40): Owner(n)
owners()
for _ in range(4): gc.collect()
assert len(kept) >= 38
for n, child, found in kept: assert child.n == n and (found is child or found is None)

# The callback of a weak reference that is dead itself does not run.
def both():
    for n in range(40):
        value = Plain(n)
        value.me = value
        value.ref = Ref(value, seen.append)
seen.clear()
both()
for _ in range(4): gc.collect()
assert not seen, seen
cache = {}
def fill(live):
    for n in live:
        cache[n] = weakref.KeyedRef(live[n], lambda ref: cache.pop(ref.key), n)
def replace(live):
    for n in list(live): live[n] = Plain(n)
    fill(live)
live = {n + 0.5: Plain(n) for n in range(30)}
fill(live)
for wait in 0, 1, 2:
    for _ in range(wait): gc.collect()
    replace(live)
    for _ in range(4): gc.collect()
    assert len(cache) == 30 and all(cache[n]() is live[n] for n in live), len(cache)
live.clear()
for _ in range(4): gc.collect()
assert len(cache) <= 2, len(cache)

# New weak references to a dead value do not keep it, nor its callbacks, waiting.
seen.clear()
refs = []
def touch():
    for ref in refs:
        value = ref()
        if value is not None: weakref.KeyedRef(value, seen.append, 0)
def add(n):
    value = Plain(n)
    refs.append(Ref(value, lambda ref: seen.append(ref.key)))
    refs[-1].key = n
for n in range(30):
    add(n)
    touch()
    clear_stack(10)
    gc.collect()
    assert len(seen) >= n - 8, (n, seen)
for _ in range(4): gc.collect()
assert set(range(28)) <= set(seen) <= set(range(30)) and len(seen) == len(set(seen)), seen

# What still leads to such a reference finds a whole one.
class Closes:
    def __del__(self): seen.append(weakref.getweakrefs(target))
target = Plain(0)
def drop():
    for n in range(30):
        ref = Ref(target)
        ref.key = n + 0.5
        closes = Closes()
        closes.me = closes
seen.clear()
drop()
for _ in range(4):
    gc.collect()
    seen.append(weakref.getweakrefs(target))
for refs in seen:
    for ref in refs: assert ref() is target and ref.key % 1 == 0.5
class Dies(Plain):
    def __del__(self): pass
def closing():
    for n in range(30):
        value = Dies(n)
        ref = Ref(value, seen.append)
        ref.key = n + 0.5
seen.clear()
refs = None
closing()
for _ in range(4): gc.collect()
for ref in seen: assert ref.key % 1 == 0.5

# Callbacks run after the `__del__` methods of the same collection, in order.
class Resource(Plain):
    open = True
    def __del__(self): self.open = False
def resources():
    for n in range(20):
        first, resource = Plain(n), Resource(n)
        refs.append(weakref.ref(first, lambda _, other=weakref.ref(resource): kept.append(other())))
        weakref.finalize(first, seen.append, n)
refs = []
kept.clear()
seen.clear()
resources()
for _ in range(4): gc.collect()
assert len(seen) >= 18 and (stress or seen == sorted(seen)), seen
assert stress or all(value is None or value.open for value in kept)

# A callback can get a value that is too new to be collected, whole.
def recent(refs):
    old, first = Plain({"k": [1, 2]}), Plain(0)
    for _ in range(2): gc.collect()
    new = Plain(old)
    refs.append(weakref.ref(first, lambda _, new=weakref.ref(new): kept.append(new())))
for _ in range(20):
    refs = []
    kept.clear()
    recent(refs)
    clear_stack(30)
    for _ in range(3): gc.collect()
    for value in kept: assert value is None or value.n.n == {"k": [1, 2]}
"#;
	assert_script_passes("pon-weakref-order", source);
	assert_script_passes_with("pon-weakref-order-stress", source, &[
		("PON_GC_STRESS", "50"),
		("PON_GC_POISON", "1"),
	]);
}

#[test]
fn handlers_still_catch_errors_after_many_calls() {
	const SOURCE: &str = r#"
import time

def convert(number, text):
    result = number + 1
    try: result += int(text)
    except ValueError: return result
    return result * 2
def nested(number, divisor):
    result = number + 1
    try:
        try: result += number // divisor
        except KeyError: return 'wrong handler'
    except ZeroDivisionError: result += 100
    return result
def in_loop(number, divisor):
    total = 0
    for i in range(5):
        try: total += number // (divisor + i)
        except ZeroDivisionError:
            total += 1000
            continue
        total += 1
    return total
def finishes(number, divisor):
    steps = []
    try: steps.append(number // divisor)
    except ZeroDivisionError: steps.append('except')
    finally: steps.append(number + 1)
    return steps
class Suppress:
    def __enter__(self): return self
    def __exit__(self, kind, error, traceback): return kind is not None
def suppressed(number, divisor):
    with Suppress():
        number += 1
        number //= divisor
        number += 10
    return number
def deleted(number, keep):
    try:
        if not keep: del number
        return number + 1
    except UnboundLocalError: return 'unbound'
def unassigned(number, keep):
    if keep: other = number
    try: return other + 1
    except UnboundLocalError: return 'unbound'

for function, good, bad, expected in [
    (convert, (7, '3'), (7, 'x'), 8),
    (nested, (7, 3), (7, 0), 108),
    (in_loop, (7, 3), (7, 0), 1017),
    (finishes, (7, 3), (7, 0), ['except', 8]),
    (suppressed, (7, 3), (7, 0), 8),
    (deleted, (7, 3), (7, 0), 'unbound'),
    (unassigned, (7, 3), (7, 0), 'unbound'),
]:
    assert function(*bad) == expected, ('cold', function.__name__)
    for _ in range(300): function(*good)
    # The optimized code is compiled on another thread.
    time.sleep(0.1)
    for _ in range(300):
        assert function(*bad) == expected, ('hot', function.__name__)
"#;
	assert_script_passes("pon-hot-handlers", SOURCE);
	// The optimizing tier must leave these functions alone.
	assert_script_passes_with("pon-hot-handlers-opt", SOURCE, &[("PON_OPTIMIZE", "1")]);
}

#[test]
fn ordinary_code_does_the_same_after_many_calls() {
	let source = r#"
import time
def count_down(n):
    while n > 0: n = n - 1
    return n
def less(a, b): return a < b
def negated(a): return not a
def add_then_divide(a, b):
    a = a + 1
    5 % b
    return a
def branch(n):
    x = 0
    if n < 0: x = 1.5
    return x
def last(n):
    for i in range(n): pass
    return i
def range(n): return [10, 20]
def own_range():
    total = 0
    for i in range(3): total = total + i
    return total
def result(function, args):
    try: return repr(function(*args))
    except Exception as error: return type(error).__name__
cases = [(count_down, (0,), (3,)), (less, (1, 2), (2, 1)), (negated, (1,), (0,)),
         (add_then_divide, (3, 2), (1, 2.0)), (branch, (1,), (-1,)), (own_range, (), ())]
for function, usual, other in cases:
    before = [result(function, usual), result(function, other)]
    for _ in [0] * 300: function(*usual)
    time.sleep(0.05)
    for _ in [0] * 300: function(*usual)
    assert [result(function, usual), result(function, other)] == before, function.__name__
"#;
	assert_script_passes("pon-hot-code", source);
	assert_script_passes_with("pon-hot-code-optimized", source, &OPTIMIZE);
}

#[cfg(unix)]
#[test]
fn hot_functions_share_locals_with_closures_and_builtins() {
	let source = r#"
import weakref
def captured(n):
    seen = []
    def note(x): seen.append(x)
    for i in range(n):
        if i % 4000 == 0: note(i)
    return seen
assert captured(12001) == [0, 4000, 8000, 12000]

def make():
    a = "a"; c = "c"
    def inner(n):
        b = "own"
        def get(): return b
        i = 0
        while i < n: i += 1
        b = "changed"
        return b, get()
        return a, c
    def show(): return a, c
    return inner, show
inner, show = make()
for _ in range(3): assert inner(12000) == ("changed", "changed")
assert show() == ("a", "c")

def nested(n, m):
    t = 0
    for i in range(n):
        for j in range(m):
            try: t += j // (i % 3)
            except ZeroDivisionError as error: t -= 1
    return t
expected = 3 * (sum(range(3000)) + sum(j // 2 for j in range(3000)) - 3000)
assert [nested(9, 3000) for _ in range(3)] == [expected] * 3

def outcome(function, *args):
    try: return repr(function(*args))
    except Exception as error: return type(error).__name__ + str(error)
def local(function):
    n = 1; n = n + 2
    return function(n)
def indexed(items):
    n = 0; n = n + 1
    items[n] = n
    items += (n,)
    return items[n], items[n:], [n], (n, n), {n: n}, f"{n}", repr(list[int, n])
uses = [iter, memoryview, vars, weakref.ref, lambda n: isinstance(n, int), type, hash, str,
        lambda n: "abc"[n:], lambda n: weakref.WeakSet([n])]
def direct():
    n = 1; n = n + 2
    results = []
    for use in uses:
        try: results.append(repr(use(n)))
        except TypeError as error: results.append(str(error))
    try: iter(n)
    except TypeError as error: results.append(str(error))
    try: isinstance(1, n)
    except TypeError as error: results.append("isinstance")
    return results
first = [outcome(local, use) for use in uses], direct(), indexed([0, 0, 0])
for _ in range(60):
    assert ([outcome(local, use) for use in uses], direct(), indexed([0, 0, 0])) == first

def closure(k):
    def body(n):
        t = 0
        while n: t += n * k; n -= 1
        return t
    return body
for k in range(100):
    body = closure(k)
    for _ in range(20): assert body(3) == 6 * k
"#;
	assert_script_passes("pon-hot-closures", source);
	assert_script_passes_with("pon-hot-closures-optimized", source, &OPTIMIZE);
}

#[cfg(unix)]
#[test]
fn blocked_signals_wait_for_the_program() {
	let source = r#"
import faulthandler, os, signal
def total(n):
    t = 0
    for i in range(n): t += i
    return t
everything = signal.valid_signals()
before = signal.pthread_sigmask(signal.SIG_BLOCK, [])
for _ in range(40): total(2000)  # starts the background compiler
faulthandler.dump_traceback_later(600)
signal.pthread_sigmask(signal.SIG_BLOCK, everything)
assert signal.SIGUSR1 in signal.pthread_sigmask(signal.SIG_BLOCK, [])
# Would end the program if another thread took it.
os.kill(os.getpid(), signal.SIGUSR1)
os.kill(os.getpid(), signal.SIGTRAP)
for _ in range(40): total(2000)
assert signal.sigpending() == {signal.SIGUSR1, signal.SIGTRAP}, signal.sigpending()
assert signal.sigwait({signal.SIGTRAP}) == signal.SIGTRAP
assert signal.sigwait({signal.SIGUSR1}) == signal.SIGUSR1
signal.pthread_sigmask(signal.SIG_UNBLOCK, everything)
assert signal.pthread_sigmask(signal.SIG_SETMASK, before) == set()
faulthandler.cancel_dump_traceback_later()
"#;
	assert_script_passes("pon-signals", source);
	assert_script_passes_with("pon-signals-background", source, &[("PON_OPTIMIZE", "1")]);
}

#[cfg(unix)]
#[test]
fn hot_functions_import_fork_and_make_functions() {
	let source = r#"
import gc, os, sys, tempfile
with tempfile.TemporaryDirectory() as folder:
    sys.path.insert(0, folder)
    def module(name, source):
        with open(os.path.join(folder, name + ".py"), "w") as file: file.write(source)
    module("hot_loop", "i = 0\nwhile i < 12000: i += 1\nresult = i\n")
    module("short_loop", "names = []\nfor n in 'abc': names.append(n)\n")
    ends = []
    def before(count):
        total = 0
        for i in range(count): total += i
        import short_loop
        ends.append(total)
        return total, short_loop.names
    def after():
        while True:
            done = 1
            if done: break
        import hot_loop
        ends.append("after")
        return hot_loop.result
    assert before(12000) == (71994000, ["a", "b", "c"])
    assert after() == 12000
    assert ends == [71994000, "after"]

def make(a):
    b = a + 1
    def inner(x): return x + b
    return inner
made = [make(i) for i in range(60)]
assert [f(1) for f in made] == list(range(2, 62))
assert len({f.__code__ for f in made}) == 1

freed = []
class Held:
    def __del__(self): freed.append(1)
def closure(held):
    def body(x):
        if held: return x + 1
    return body
def use(count):
    for _ in range(count):
        body = closure(Held())
        for i in range(20): assert body(i) == i + 1
use(40)
child = os.fork()
if child == 0:
    freed.clear()
    use(60)
    for _ in range(50):
        gc.collect()
        if len(freed) > 40: os._exit(0)
        use(1)
        import time; time.sleep(0.02)
    os._exit(1)
assert os.waitpid(child, 0)[1] == 0

try: from pon import tier
except ImportError: tier = lambda function: "tier0"
def queued(n):
    t = 0
    for i in range(n): t += i * 3 % 7
    return t
body = "    x = x + a * 2 - 1 if x < a else x - 1\n" * 60
space = {}
exec("".join(f"def f{i}(a):\n    x = a\n{body}    return x\n" for i in range(6)), space)
for i in range(6):
    for _ in range(16): space[f"f{i}"](3)
for _ in range(16): queued(1)
child = os.fork()
if child == 0:
    # Calls nothing else, because that could start the compiler too.
    for _ in range(40): queued(20000)
    os._exit(tier(queued) == "queued")
assert os.waitpid(child, 0)[1] == 0
"#;
	assert_script_passes("pon-hot-imports", source);
	assert_script_passes_with("pon-hot-imports-optimized", source, &OPTIMIZE);
	assert_script_passes_with("pon-hot-imports-background", source, &[("PON_OPTIMIZE", "1")]);
}

/// Compiles with inline paths as soon as a function is hot.
#[cfg(unix)]
const OPTIMIZE: [(&str, &str); 2] = [("PON_OPTIMIZE", "1"), ("PON_SYNC_TIERUP", "1")];

#[cfg(unix)]
#[test]
fn inline_int_operators_agree_with_the_runtime() {
	let source = r#"
import operator
binary = [
    (lambda a, b: a + b, operator.add), (lambda a, b: a - b, operator.sub),
    (lambda a, b: a * b, operator.mul), (lambda a, b: a // b, operator.floordiv),
    (lambda a, b: a % b, operator.mod), (lambda a, b: a & b, operator.and_),
    (lambda a, b: a | b, operator.or_), (lambda a, b: a ^ b, operator.xor),
    (lambda a, b: a >> b, operator.rshift), (lambda a, b: a < b, operator.lt),
    (lambda a, b: a <= b, operator.le), (lambda a, b: a > b, operator.gt),
    (lambda a, b: a >= b, operator.ge), (lambda a, b: a == b, operator.eq),
    (lambda a, b: a != b, operator.ne), (lambda a, b: a is b, operator.is_),
    (lambda a, b: a is not b, operator.is_not),
    (lambda a, b: True if a < b else False, operator.lt),
    (lambda a, b: True if a == b else False, operator.eq),
]
unary = [(lambda a: -a, operator.neg), (lambda a: +a, operator.pos),
         (lambda a: ~a, operator.invert), (lambda a: not a, operator.not_),
         (lambda a: True if a else False, operator.truth)]
class Int(int): pass
edges = [0, 1, 7, 64, 2**32, 3037000500, 2**62 - 1, 2**62, 2**63, 2**70]
values = [n for edge in edges for n in (edge, -edge)] + [True, False, 2.5, -0.0, "", None, Int(3)]
def result(function, *args):
    try: value = function(*args)
    except Exception as error: return type(error)
    return type(value), repr(value)
for function, _ in binary:
    for i in range(50): function(i, 3)
for function, _ in unary:
    for i in range(50): function(i)
for a in values:
    for function, expected in unary:
        assert result(function, a) == result(expected, a), (expected, a)
    for b in values:
        for function, expected in binary:
            assert result(function, a, b) == result(expected, a, b), (expected, a, b)

def same(a, b): return a is b, a is not b, id(a) == id(b)
for _ in range(50):
    for n in (1, -5, 1000):
        [listed] = [n]
        assert same(n, listed) == (True, False, True)
        assert same(n, n + 1) == (False, True, False)
        assert same(n, float(n)) == same(None, n) == (False, True, False)
"#;
	assert_script_passes("pon-inline-ints", source);
	assert_script_passes_with("pon-inline-ints-optimized", source, &OPTIMIZE);
}

#[cfg(unix)]
#[test]
fn function_code_equality_tells_bodies_apart() {
	assert_script_passes(
		"pon-code-equality",
		r#"
import marshal
f = lambda x: x + 1
g = lambda x: x + 2
assert f.__code__ == f.__code__
assert hash(f.__code__) == hash(f.__code__)
assert f.__code__ != g.__code__
assert len({f.__code__: 1, g.__code__: 2}) == 2
def make():
    def inner(): pass
    return inner
assert make().__code__ == make().__code__
assert f.__code__.replace() == f.__code__
assert f.__code__.replace(co_name="other") != f.__code__
again = marshal.loads(marshal.dumps(f.__code__))
assert again == f.__code__ and hash(again) == hash(f.__code__)
assert again != g.__code__
assert marshal.dumps(again) == marshal.dumps(f.__code__)
"#,
	);
}

#[cfg(unix)]
#[test]
fn advertised_os_capabilities_work() {
	assert_script_passes(
		"pon-os-capabilities",
		r#"
import os, sys, tempfile
open("f", "w").close()
os.symlink("f", "link")
os.chmod("f", 0o600, follow_symlinks=False)
assert os.stat("f").st_mode & 0o777 == 0o600
if sys.platform != "darwin":
    assert os.chmod not in os.supports_follow_symlinks
    try:
        os.chmod("link", 0o644, follow_symlinks=False)
    except NotImplementedError:
        pass
    else:
        raise AssertionError("chmod changed a symlink")
assert os.stat("f").st_mode & 0o777 == 0o600
tempfile._resetperms("f")
assert os.stat("f").st_mode & 0o777 == 0o700
assert os.chown in os.supports_fd
fd = os.open("f", os.O_RDONLY)
os.chown(fd, -1, -1)
for extra in ({"dir_fd": fd}, {"follow_symlinks": False}):
    try:
        os.chown(fd, -1, -1, **extra)
    except ValueError:
        pass
    else:
        raise AssertionError(extra)
os.close(fd)
try:
    os.chown(fd, -1, -1)
except OSError:
    pass
else:
    raise AssertionError("chown accepted a closed descriptor")
"#,
	);
}

#[cfg(unix)]
#[test]
fn decimal_is_exempt_from_the_int_digit_limit() {
	assert_script_passes(
		"pon-decimal-limit",
		r#"
from decimal import Decimal
big = 1 << 20000
assert len(str(Decimal(big))) == 6021
assert len(str(Decimal("1" * 5000))) == 5000
assert Decimal(big) == big
assert int(Decimal(big)) == big
for call in (lambda: str(big), lambda: repr(big), lambda: f"{big}", lambda: int("1" * 5000)):
    try:
        call()
    except ValueError:
        pass
    else:
        raise AssertionError("the limit must still apply outside decimal")
"#,
	);
}

#[cfg(unix)]
#[test]
fn paths_accept_bytes_subclasses_and_name_the_call_in_errors() {
	assert_script_passes(
		"pon-path-arguments",
		r#"
import os
class B(bytes): pass
class P:
    def __fspath__(self): return b"d"
os.mkdir(B(b"d"))
with open(B(b"d/x"), "w") as f:
    f.write("hi")
os.symlink("x", "d/l")
assert os.stat(B(b"d/x")).st_size == 2
assert sorted(os.listdir(B(b"d"))) == [b"l", b"x"]
assert sorted(os.listdir(P())) == [b"l", b"x"]
assert os.readlink(B(b"d/l")) == b"x"
assert sorted(e.name for e in os.scandir(B(b"d"))) == [b"l", b"x"]
os.unlink(B(b"d/l"))
def message(call, *args):
    try:
        call(*args)
    except TypeError as error:
        return str(error)
    raise AssertionError(call)
assert message(os.stat, 1.5) == "stat: path should be string, bytes, os.PathLike or integer, not float"
assert message(os.listdir, 1.5) == "listdir: path should be string, bytes, os.PathLike, integer or None, not float"
assert message(os.unlink, 1) == "unlink: path should be string, bytes or os.PathLike, not int"
"#,
	);
}

#[cfg(unix)]
#[test]
fn comparisons_follow_cpython_for_slices_views_and_code() {
	assert_script_passes(
		"pon-comparisons",
		r#"
from array import array
import operator
def unordered(a, b):
    for compare in (operator.lt, operator.le, operator.gt, operator.ge):
        try:
            compare(a, b)
        except TypeError as error:
            assert "not supported between" in str(error), error
        else:
            raise AssertionError((a, b))
def f(): pass
unordered(f.__code__, f.__code__)
unordered(compile("1", "a", "eval"), compile("2", "a", "eval"))
unordered(memoryview(b"a"), memoryview(b"b"))
unordered(slice(1), 1)
assert slice(1, 2) < slice(1, 3) and slice(1, 2) <= slice(1, 2) and slice(2) > slice(1)
assert not slice(1, 2) < slice(1, 2)
assert slice(1) == slice(1) != slice(2) and slice(1) != 1
try:
    slice(None, 1) < slice(1, 1)
except TypeError:
    pass
else:
    raise AssertionError("None ordered against int")

for code in "bBhHiIlLqQ":
    view = memoryview(array(code, [1, 2, 3]))
    assert view == view and view == array(code, [1, 2, 3]), code
    assert view != memoryview(array(code, [1, 2, 4])), code
assert memoryview(array("h", [1, -2])) == memoryview(array("i", [1, -2]))
assert memoryview(array("h", [1])) == memoryview(array("d", [1.0]))
assert memoryview(array("Q", [2**64 - 1])) != memoryview(array("q", [-1]))
assert memoryview(array("q", [2**53 + 1])) != memoryview(array("d", [2.0**53]))
assert memoryview(array("d", [0.0])) == memoryview(array("d", [-0.0]))
nan = memoryview(array("d", [float("nan")]))
assert nan != nan
assert memoryview(array("h", [1])) != b"\x01\x00"
assert memoryview(b"ab") == b"ab" == memoryview(bytearray(b"ab")) and memoryview(b"ab") != "ab"
wide = memoryview(array("w"))
assert wide != wide and memoryview(b"") == memoryview(array("d"))
class Verdict:
    def __init__(self, truth): self.truth = truth
    def __eq__(self, other): return self
    def __bool__(self):
        if self.truth is None: raise KeyError("truth")
        return self.truth
assert slice(Verdict(True)) == slice(1) and slice(Verdict(False)) != slice(1)
try:
    slice(Verdict(None)) == slice(1)
except KeyError:
    pass
else:
    raise AssertionError("the error from __bool__ was lost")
released, other = memoryview(b"ab"), memoryview(b"ab")
released.release()
assert released == released and released != other and released != b"ab"
"#,
	);
}

#[cfg(unix)]
/// An integer beyond 64 bits is true. The shortcut for exact ints read only the
/// inline payload, which is 0 for one.
#[test]
fn run_treats_big_integers_as_true() {
	assert_script_passes(
		"pon-big-integer-truth",
		r#"
import operator

def truths(value):
    looped = 0
    while value and looped < 3: looped += 1
    return [
        bool(value), not value, True if value else False, bool(value and 1), operator.truth(value),
        any([value]), all([value]), list(filter(None, [value])) == [value], looped == 3,
        [1 for _ in [0] if value] == [1],
    ]

for value in (1, 2**62, 2**63 - 1, -2**63, 2**63, -2**63 - 1, 2**64, -2**64, 10**30, -10**30):
    for sign in (value, int(str(value))):
        assert truths(sign) == [True, False] + [True] * 8, value
for value in (0, 2**64 - 2**64, 0 * 10**30):
    assert truths(value) == [False, True] + [False] * 8, value

def count(value):
    counted = 0
    for _ in range(3000):
        if value: counted += 1
        if not value: counted += 10**6
    return counted
assert [count(value) for value in (5, 0, 2**64, -2**70)] == [3000, 3000 * 10**6, 3000, 3000]
"#,
	);
}

#[test]
fn marshal_round_trips_large_values() {
	assert_script_passes(
		"pon-marshal-large",
		r#"
import marshal
size = 11_000_000
data = marshal.dumps(b"x" * size)
assert len(marshal.loads(data)) == size
assert len(marshal.loads(marshal.dumps("y" * size))) == size
big = (1 << 3_000_000) + 12345
assert marshal.loads(marshal.dumps(big)) == big
assert marshal.loads(marshal.dumps(-big)) == -big
for bad in (b"l\xff\xff\xff\x7f", b"s\xff\xff\xff\x7f"):
    try:
        marshal.loads(bad)
    except EOFError:
        pass
    else:
        raise AssertionError(bad)
"#,
	);
}

#[cfg(unix)]
#[test]
fn popen_reports_the_exit_status() {
	assert_script_passes(
		"pon-popen",
		r#"
import os
assert os.popen("exit 0").close() is None
assert os.waitstatus_to_exitcode(os.popen("exit 42").close()) == 42
assert os.popen("kill -9 $$").close() == -9 << 8
with os.popen("printf 'a\\nb\\r\\n'") as stream:
    assert not stream.closed
    assert list(stream) == ["a\n", "b\n"]
assert stream.closed
with os.popen("echo hello") as stream:
    assert stream.readline() == "hello\n"
try:
    with os.popen("printf '\\377'") as stream:
        stream.read()
except UnicodeDecodeError:
    pass
else:
    raise AssertionError("invalid UTF-8 was replaced")
"#,
	);
}

#[cfg(unix)]
#[test]
fn slices_may_end_before_they_start() {
	assert_script_passes(
		"pon-slices",
		r#"
from array import array
def make(): return array("h", range(5))
assert make()[3:1] == array("h")
a = make()
del a[3:1]
assert a == make()
a[3:1] = array("h", [9])
assert a.tolist() == [0, 1, 2, 9, 3, 4]
a[2:4] = array("h")
assert a.tolist() == [0, 1, 3, 4]
items = [0, 1, 2, 3]
assert items[3:1] == []
del items[3:1]
items[3:1] = [9]
assert items == [0, 1, 2, 9, 3]
items[2:0] = []
assert items == [0, 1, 2, 9, 3]
def raises(kind, action):
    try:
        action()
    except kind:
        return True
    return False
assert raises(ValueError, lambda: items.__setitem__(slice(None, None, 2), [1]))
import sys
assert raises(MemoryError, lambda: [0, 1] * sys.maxsize)
assert raises(MemoryError, lambda: (0,) * (sys.maxsize // 4))
assert [] * sys.maxsize == []
for data, overflow in (
    ("ab", OverflowError),
    ("\udc80b", OverflowError),
    (b"ab", OverflowError),
    (bytearray(b"ab"), MemoryError),
):
    assert raises(overflow, lambda: data * sys.maxsize), data
    assert raises(MemoryError, lambda: data * (sys.maxsize // 4)), data
    assert len(data * 1_000_000) == 2_000_000
    assert not data[:0] * sys.maxsize
a = make()
a[::2] = array("h")
assert a.tolist() == [1, 3]
data = bytearray(b"abcd")
data[::2] = b""
assert data == b"bd"
"#,
	);
}

#[test]
fn a_module_namespace_belongs_to_one_module() {
	assert_script_passes(
		"pon-module-namespaces",
		r#"
import _imp, importlib.util, os, signal, sys, threading, time

sys.path.insert(0, os.getcwd())
def module(name, source):
    os.makedirs(os.path.dirname(name) or ".", exist_ok=True)
    with open(name + ".py", "w") as file:
        file.write(source)

# An old copy of a module and its replacement do not share globals.
module("twin", """kept = globals()
value = "original"
def store(**new): globals().update(new)
def store_kept(**new): kept.update(new)
def read(): return eval("value"), globals()["value"], value
""")
import twin as old
del sys.modules["twin"]
import twin as new
old.store(value="old")
assert old.read() == ("old",) * 3 and old.value == "old"
old.store_kept(other=1)
vars(old)["more"] = 2
assert (old.other, old.more) == (1, 2)
assert not hasattr(new, "other") and not hasattr(new, "more")
assert new.read() == ("original",) * 3
vars(old).clear()
assert new.read() == ("original",) * 3
new.store(value="new")
assert sys.modules["twin"].value == "new"

# The functions of a module that put another object in its place still work.
module("proxied", """import sys
value = "proxied"
class Proxy:
    evaluate = staticmethod(lambda source: eval(source))
    def execute(self, source): exec(source, globals())
sys.modules[__name__] = Proxy()
""")
import proxied
proxied.execute("len = lambda _: value")
assert (proxied.evaluate("value"), proxied.evaluate("len([])")) == ("proxied",) * 2
assert len([1, 2]) == 2

# Updating a namespace writes nothing but the new items.
module("family/__init__", "kept = globals()\n")
module("family/child", "")
import family.child
assert vars(family)["child"] is family.child
del sys.modules["family.child"]
import family.child
family.kept.update(added=1)
assert family.child is sys.modules["family.child"] and family.added == 1
assert family.__spec__ is not None

# So does replacing a submodule from its package.
module("shelf/__init__", """import sys
from . import book
kept = book
sys.modules[__name__ + ".book"] = object()
""")
module("shelf/book", """value = "book"
def read(): return eval("value"), globals()["value"]
""")
import shelf.book
assert shelf.kept.read() == ("book",) * 2

# A module that comes back is still one namespace, under its own name.
module("back", """import dataclasses, sys
value = "back"
def frame(): return sys._getframe().f_globals
def store(new):
    global value
    value = new
def make():
    @dataclasses.dataclass
    class Point:
        x: int = 0
    return Point
""")
import back as first
del sys.modules["back"]
import back as second
sys.modules["back"] = first
import back
assert back is first and second is not first
first.store("changed")
assert first.frame()["value"] == "changed" and second.frame()["value"] == "back"
assert first.frame() is vars(first)
first.frame().setdefault("added", 1)
assert first.added == 1 and not hasattr(second, "added")
assert first.make().__init__.__module__ == "back"

# setdefault() and pop() change the module as well.
globals().setdefault("early", 1)
globals().update(late=2)
assert (early, late) == (1, 2)
globals().pop("early")
try:
    early
    assert False, "still bound"
except NameError:
    pass

# `import a.b` binds `a`, also after `a` was forgotten.
del sys.modules["family"]
import family.child
assert family.__name__ == "family"

# Timeouts that no wait can have.
free = threading.Lock()
done = threading.Thread(target=len, args=("",))
done.start()
for wait in (lambda time: free.acquire(True, time), done.join, time.sleep):
    for timeout, error in ((float("inf"), OverflowError), (1e20, OverflowError), (float("nan"), ValueError)):
        try:
            wait(timeout)
            assert False, "accepted"
        except error:
            pass
assert not free.locked()

# Handlers run before a wait returns, and can end it.
seen = []
def note(*args): seen.append(1)
def fail(*args): raise KeyError("handler")
if hasattr(signal, "setitimer"):
    lock = threading.Lock()
    lock.acquire()
    idle = threading.Thread(target=time.sleep, args=(1,))
    idle.start()
    waits = [
        lambda: lock.acquire(True, 0.2),
        lambda: idle.join(0.2),
        lambda: time.sleep(0.2),
    ]
    for wait in waits:
        signal.signal(signal.SIGALRM, note)
        signal.setitimer(signal.ITIMER_REAL, 0.05)
        seen.clear()
        wait()
        assert seen == [1]
        signal.signal(signal.SIGALRM, fail)
        signal.setitimer(signal.ITIMER_REAL, 0.05)
        try:
            wait()
            assert False, "not interrupted"
        except KeyError:
            pass

    # A handler can use the lock that its thread is waiting for.
    def use(*args):
        time.sleep(0.4)
        with shared: seen.append(1)
    shared = threading.Lock()
    shared.acquire()
    signal.signal(signal.SIGALRM, use)
    signal.setitimer(signal.ITIMER_REAL, 0.1)
    threading.Timer(0.3, shared.release).start()
    seen.clear()
    with shared: assert seen == [1]

    # A wait on a condition has its lock back when a handler raises.
    condition = threading.Condition()
    held = threading.Event()
    def busy():
        with condition:
            condition.notify()
            held.set()
            time.sleep(0.4)
    signal.signal(signal.SIGALRM, fail)
    try:
        with condition:
            threading.Thread(target=busy).start()
            signal.setitimer(signal.ITIMER_REAL, 0.2)
            condition.wait()
            time.sleep(0.1)
        assert False, "not interrupted"
    except KeyError:
        pass

    # A waiter that gives up leaves the import lock to the next one.
    got = []
    def second():
        _imp.acquire_lock()
        got.append(1)
        _imp.release_lock()
    held = threading.Event()
    def holder():
        _imp.acquire_lock()
        held.set()
        time.sleep(0.3)
        _imp.release_lock()
    threads = [threading.Thread(target=holder)]
    threads[0].start()
    held.wait()
    threads.append(threading.Thread(target=second))
    threads[1].start()
    signal.setitimer(signal.ITIMER_REAL, 0.1)
    try:
        _imp.acquire_lock()
        _imp.release_lock()
    except KeyError:
        try:
            _imp.release_lock()
        except RuntimeError:
            pass
    for thread in threads:
        thread.join(20)
    assert got == [1] and not _imp.lock_held()
"#,
	);
}

#[test]
fn threads_import_and_define_classes_independently() {
	assert_script_passes(
		"pon-thread-imports",
		r#"
import builtins, importlib, os, sys, threading, time

sys.path.insert(0, os.getcwd())
def module(name, source):
    os.makedirs(os.path.dirname(name) or ".", exist_ok=True)
    with open(name + ".py", "w") as file:
        file.write(source)

def run(*targets):
    errors = []
    def guarded(target):
        try:
            target()
        except BaseException as error:
            errors.append(repr(error))
    threads = [threading.Thread(target=guarded, args=(t,), daemon=True) for t in targets]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(60)
    assert not any(thread.is_alive() for thread in threads), "deadlock"
    assert not errors, errors

# Each module body uses its own globals, and so do other threads meanwhile.
for k in range(4):
    module(f"own{k}", f"""import time
me = {k}
seen = []
for _ in range(10):
    time.sleep(0.002)
    seen.append(me)
class C:
    who = me
def get(): return me
""")
def own(k):
    def check():
        m = __import__(f"own{k}")
        assert m.__name__ == m.get.__module__ == m.C.__module__ == f"own{k}"
        assert (m.me, set(m.seen), m.C.who, m.get()) == (k, {k}, k, k)
    return check
marker = "main"
def reader():
    for _ in range(300):
        assert marker == "main"
        time.sleep(0)
run(*[own(k) for k in range(4)], reader)

# A module is loaded once, and nobody sees it half-initialized.
builtins.runs = 0
module("shared", """import builtins, time
builtins.runs += 1
time.sleep(0.1)
done = 1
""")
module("package/__init__", """import time
from . import child
time.sleep(0.1)
done = 1
""")
module("package/child", "done = 1\n")
def statement():
    import shared
    assert shared.done
def from_import():
    from shared import done
def function():
    assert importlib.import_module("shared").done
def submodule():
    import package.child
    assert package.done
run(*[statement, from_import, function, submodule] * 3)
assert builtins.runs == 1

# A failed import is tried again by the threads that waited for it.
builtins.tries = 0
module("flaky", """import builtins, time
builtins.tries += 1
time.sleep(0.05)
if builtins.tries == 1: raise ImportError("first")
""")
failures = []
def flaky():
    try:
        import flaky
    except ImportError:
        failures.append(1)
run(*[flaky] * 4)
assert (len(failures), builtins.tries) == (1, 2)

# Threads that enter a cycle of imports at different places do not deadlock.
for a, b in ("ab", "ba"):
    module(f"cycle_{a}", f"import time\ntime.sleep(0.05)\nimport cycle_{b}\ndone = 1\n")
    module(f"mixed_{a}", f"""import importlib, time
time.sleep(0.05)
importlib.import_module("mixed_{b}")
done = 1
""")
run(*[lambda n=n: __import__(n) for n in ("cycle_a", "cycle_b", "mixed_a", "mixed_b")],
    lambda: importlib.import_module("mixed_a"))
assert all(sys.modules[n].done for n in ("cycle_a", "cycle_b", "mixed_a", "mixed_b"))

# The same, with a package whose body imports its own submodule.
for how in ("import cyclic.child", "importlib.import_module('cyclic.child')"):
    module("cyclic/__init__", f"import importlib, time\ntime.sleep(0.05)\n{how}\ndone = 1\n")
    module("cyclic/child", "import time\ntime.sleep(0.02)\ndone = 1\n")
    for name in ("cyclic", "cyclic.child"):
        sys.modules.pop(name, None)
    run(lambda: __import__("cyclic"), lambda: importlib.import_module("cyclic.child"))
    assert sys.modules["cyclic"].done and sys.modules["cyclic.child"].done

# A submodule is not handed out by its package before it has loaded.
module("lazy/__init__", "")
module("lazy/child", "import time\ntime.sleep(0.2)\ndone = 1\n")
import lazy
def late():
    while not hasattr(lazy, "child"):
        time.sleep(0.001)
    from lazy import child
    assert child.done
run(lambda: __import__("lazy.child"), late)

# Re-importing a module never exposes one that is still loading.
module("again", "a = b = c = d = 1\nlast = 1\n")
def reload():
    for _ in range(40):
        sys.modules.pop("again", None)
        import again
        assert again.last
run(*[reload] * 3)

# A signal handler can interrupt the wait.
module("slow", "import time\ntime.sleep(1.5)\ndone = 1\n")
import signal
class Interrupt(Exception): pass
def interrupt(*args): raise Interrupt
if hasattr(signal, "setitimer"):
    loading = threading.Thread(target=lambda: __import__("slow"))
    loading.start()
    while "slow" not in sys.modules:
        time.sleep(0.001)
    previous = signal.signal(signal.SIGALRM, interrupt)
    signal.setitimer(signal.ITIMER_REAL, 0.1)
    try:
        import slow
        assert False, "not interrupted"
    except Interrupt:
        assert loading.is_alive()
    signal.signal(signal.SIGALRM, previous)
    loading.join()
    import slow
    assert slow.done

# `globals()`, `eval` and `exec` use the module that defines the function, also
# in a thread started by that module's body.
module("spaces", """import threading
value = "spaces"
seen = []
def look():
    exec("made = value", globals())
    globals()["stored"] = 1
    seen.append((globals()["__name__"], eval("value"), made, stored))
thread = threading.Thread(target=look)
thread.start()
thread.join()
""")
value = "main"
import spaces
spaces.look()
assert spaces.seen == [("spaces", "spaces", "spaces", 1)] * 2, spaces.seen
assert "made" not in globals() and "stored" not in globals()

# Threads that evaluate in one module each get their own result, and share its
# namespace safely.
def evaluate(k):
    def check():
        for i in range(60):
            assert eval(f"{k} + {i}") == k + i
    return check
run(*map(evaluate, (0, 1000, 2000)))
namespaces = []
def mutate(k):
    def change():
        space = vars(spaces)
        namespaces.append(space)
        for i in range(300):
            setattr(spaces, f"x{k}_{i % 20}", i)
            space[f"y{k}_{i % 20}"] = i
            assert getattr(spaces, f"y{k}_{i % 20}") == i
            assert not hasattr(spaces, "missing")
            delattr(spaces, f"x{k}_{i % 20}")
    return change
run(*map(mutate, range(3)))
assert all(space is vars(spaces) for space in namespaces)

# Class bodies keep to their own thread.
def classes(k):
    def define():
        for _ in range(100):
            class C:
                a = k
                time.sleep(0)
                b = a + 1
            assert (C.a, C.b) == (k, k + 1)
    return define
run(*map(classes, (1, 100, 1000)))
"#,
	);
}

#[cfg(unix)]
#[test]
fn deep_native_recursion_raises_recursion_error() {
	assert_script_passes(
		"pon-native-recursion",
		r#"
import itertools, os, sys, tempfile, threading
from collections import deque
from types import SimpleNamespace

def nest(step, value=(), depth=50_000):
    for _ in range(depth):
        value = step(value)
    return value

wrap = lambda value: [value]
pair = lambda value: (value,)
lists = nest(wrap), nest(wrap)
tuples = nest(pair), nest(pair)
cases = {
    "repr list": lambda: repr(lists[0]),
    "repr tuple": lambda: repr(tuples[0]),
    "repr dict": lambda value=nest(lambda v: {1: v}): repr(value),
    "repr deque": lambda value=nest(lambda v: deque([v])): repr(value),
    "repr namespace": lambda value=nest(lambda v: SimpleNamespace(v=v)): repr(value),
    "repr alias": lambda value=nest(lambda v: list[v]): repr(value),
    "str exception": lambda value=nest(ValueError, depth=200_000): str(value),
    "percent": lambda: "%s" % (lists[0],),
    "format": lambda: f"{lists[0]}",
    "equal": lambda: lists[0] == lists[1],
    "equal tuples": lambda: tuples[0] == tuples[1],
    "less": lambda: lists[0] < lists[1],
    "in": lambda: lists[0] in [lists[1]],
    "sorted": lambda: sorted(lists),
    "hash": lambda: hash(tuples[0]),
    "tuple hash": lambda: tuples[0].__hash__(),
    "set": lambda: {tuples[0]},
    "isinstance": lambda value=nest(pair, (str,), 200_000): isinstance(1, value),
    "issubclass": lambda value=nest(pair, (str,), 200_000): issubclass(int, value),
}
for name, step in (
    ("map", lambda v: map(abs, v)),
    ("filter", lambda v: filter(None, v)),
    ("zip", zip),
):
    for consume in (list, set, bytes, sum, dict, max):
        source = nest(step, iter([1]))
        cases[f"{consume.__name__} {name}"] = lambda c=consume, s=source: c(s)
    source = nest(step, iter([1]))
    cases[f"display {name}"] = lambda s=source: {*s}
# A failed chain may have used up its source, so each call gets a new one.
cases["list chain"] = lambda: list(nest(itertools.chain, iter([1])))

failures = []
def run_all():
    # The second round shows that the first left nothing behind.
    for _ in range(2):
        for name, case in cases.items():
            try:
                case()
            except RecursionError as error:
                if "Stack overflow" not in str(error):
                    failures.append((name, str(error)))
            except BaseException as error:
                failures.append((name, repr(error)))
            else:
                failures.append((name, "no error"))
            if repr([1, {2: (3,)}]) != "[1, {2: (3,)}]":
                failures.append((name, "broke repr"))

run_all()
for size in 0, 1 << 20:
    threading.stack_size(size)
    thread = threading.Thread(target=run_all)
    thread.start()
    thread.join()
assert not failures, failures[:5]

# Python recursion keeps its own limit and message, also when raised too far.
def forever():
    return forever()
for limit, message in (1_000, "maximum recursion depth exceeded"), (10**8, "Stack overflow"):
    sys.setrecursionlimit(limit)
    try:
        forever()
    except RecursionError as error:
        assert message in str(error), error
    else:
        raise AssertionError("no error")
sys.setrecursionlimit(1_000)

# Moderate nesting still works.
shallow = ()
for _ in range(1_000):
    shallow = (shallow,)
assert len(repr(shallow)) == 3 * 1_000 + 2
assert shallow == eval("shallow") and hash(shallow) == hash(shallow)

# A chain of imports ends in an exception, not a crash.
with tempfile.TemporaryDirectory() as root:
    for index in range(2_000):
        with open(os.path.join(root, f"link{index}.py"), "w") as file:
            file.write(f"import link{index + 1}\n")
    sys.path.insert(0, root)
    sys.setrecursionlimit(10**8)
    try:
        import link0
    except RecursionError:
        pass
    else:
        raise AssertionError("no error")
"#,
	);
}

#[cfg(unix)]
#[test]
fn protocol_errors_are_not_mistaken_for_missing_support() {
	assert_script_passes(
		"pon-swallowed-errors",
		r#"
import itertools
from collections import defaultdict, deque
from types import SimpleNamespace

class Boom(Exception):
    pass

def boom(*args):
    raise Boom

class Iterable:
    def __iter__(self):
        yield 1
        raise Boom

class NotIterable:
    __iter__ = boom

class Item:
    __repr__ = __index__ = boom
    missing = property(boom)

class Plain:
    pass

item = Item()
holder = Plain()
holder.item = item
actions = [
    lambda: getattr(item, "missing", None),
    lambda: hasattr(item, "missing"),
    lambda: bytes([item]),
    lambda: "%r" % (item,),
    lambda: "%s" % (item,),
    lambda: b"%r" % (item,),
    lambda: "{!r}".format(item),
    lambda: format([item]),
    lambda: str(ValueError(item)),
    lambda: str(ValueError(item, 1)),
    lambda: str(OSError(1, "text", item)),
    lambda: itertools.tee(NotIterable()),
]
for container in (
    [item], deque([item]), SimpleNamespace(item=item), defaultdict(int, {1: item}),
    {1: item}.values(), list[item], holder.__dict__, ValueError(item),
):
    actions += [lambda c=container: repr(c), lambda c=container: str(c)]
for source in Iterable, NotIterable:
    actions += [
        lambda s=source: {*s()},
        lambda s=source: set().update(s()),
        lambda s=source: {5}.union(s()),
        lambda s=source: {1}.issuperset(s()),
        lambda s=source: bytes(s()),
        lambda s=source: sum(s()),
        lambda s=source: sorted(s()),
        lambda s=source: max(s()),
        lambda s=source: 5 in s(),
        lambda s=source: dict([s()]),
    ]
for index, action in enumerate(actions):
    try:
        result = action()
    except Boom:
        continue
    raise AssertionError((index, result))

# An iterable is read no further than the answer needs.
def late():
    yield 1
    yield 0
    raise Boom
assert not {1}.isdisjoint(late()) and not {1}.issuperset(late())
assert {1}.issubset(late()) and {1}.intersection(late()) == {1}
assert not {1: 2}.keys().isdisjoint(late())

# Conversions ignore instance attributes, as `type(x).__int__` does.
class Row(dict):
    __getattr__ = dict.__getitem__
class BadText:
    def __repr__(self):
        return 5
    __str__ = __repr__
class BadHash:
    def __hash__(self):
        return "x"
class BadIter:
    def __iter__(self):
        raise TypeError("mine")
for action in (
    lambda: int(Row()), lambda: bytes([Row()]), lambda: str(ValueError(BadText())),
    lambda: repr(deque([BadText()])), lambda: repr([BadText()]), lambda: {BadHash()},
    lambda: {(BadHash(),): 1}, lambda: set().update(BadIter()), lambda: {*BadIter()},
    lambda: set().update(5), lambda: {1}.issubset([[]]),
):
    try:
        result = action()
    except TypeError:
        continue
    raise AssertionError(result)

class Last(StopIteration):
    pass
class Ending:
    def __iter__(self):
        return self
    def __next__(self):
        raise Last
assert sum(Ending()) == 0 and sorted(Ending()) == list(Ending()) == []
assert list(iter([NotImplemented])) == [NotImplemented]
assert {1}.union([NotImplemented]) == {1, NotImplemented}

class Delegate:
    def __iter__(self):
        return self
    def __next__(self):
        return 1
    close = property(boom)
def delegating():
    yield from Delegate()
generator = delegating()
next(generator)
assert generator.close() is None

calls = 0
class Power:
    def __pow__(self, other):
        global calls
        calls += 1
        raise Boom
try:
    pow(Power(), 2)
except Boom:
    assert calls == 1

group = ExceptionGroup("g", [ValueError(1), TypeError(2)])
matched, rest = group.split(lambda error: isinstance(error, ValueError))
assert [type(e) for e in matched.exceptions + rest.exceptions] == [ValueError, TypeError]

# Nor with one that the parent package has handled.
import os, sys, tempfile
with tempfile.TemporaryDirectory() as folder:
    os.mkdir(os.path.join(folder, "limited_package"))
    with open(os.path.join(folder, "limited_package", "__init__.py"), "w") as file:
        file.write("def f(): return f()\ntry:\n    f()\nexcept RecursionError:\n    pass\n")
    sys.path.insert(0, folder)
    try:
        import limited_package._speedups
    except ImportError:
        pass
    else:
        raise AssertionError("missing submodule")
    finally:
        sys.path.remove(folder)

# Operators and messages that subclasses and metaclasses decide.
class Int(int):
    def __pow__(self, other, modulo=None):
        return "mine"
class Delegating(int):
    def __pow__(self, other, modulo=None):
        return super().__pow__(other)
class Plain(int):
    pass
class Reflected(int):
    def __rpow__(self, other):
        return "reflected"
assert pow(Int(3), 2) == "mine" and pow(Plain(3), Plain(2)) == 9
assert pow(Delegating(3), 2) == Delegating(3) ** 2 == 9
assert Plain(5) ** Reflected(3) == 125 and pow(True, Reflected(3)) == 1

class Str(str):
    pass
class Shown(str):
    def __str__(self):
        return "shown"
assert f"{Shown('x')}" == "shown" and format(Shown("x"), ">3") == "  x"
assert format(Str("x"), ">4") == f"{Str('x'):>4}" == "   x" and f"{Str('x')}" == "x"

class NotIterable:
    __iter__ = None
class Index:
    def __index__(self):
        return 65
class NoUnion(type):
    def __or__(cls, other):
        return NotImplemented
    __ror__ = __or__
class Single(metaclass=NoUnion):
    pass
for action, message in (
    (lambda: sorted(NotIterable()), "'NotIterable' object is not iterable"),
    (lambda: {1}.union(NotIterable()), "'NotIterable' object is not iterable"),
    (lambda: bytes([int]), "'type' object cannot be interpreted as an integer"),
    (lambda: chr(Index), "'type' object cannot be interpreted as an integer"),
    (lambda: Single | None, "unsupported operand type(s) for |: 'NoUnion' and 'NoneType'"),
    (lambda: None | Single, "unsupported operand type(s) for |: 'NoneType' and 'NoUnion'"),
    (lambda: Single | Single, "unsupported operand type(s) for |: 'NoUnion' and 'NoUnion'"),
):
    try:
        result = action()
    except TypeError as error:
        assert str(error) == message, (str(error), message)
    else:
        raise AssertionError(result)
assert chr(Index()) == "A"

# Only a package's `fromlist` is read.
class BoomIter:
    def __iter__(self):
        raise Boom
assert __import__("os.path", {}, {}, late()).__name__ == "posixpath"
try:
    __import__("json", {}, {}, BoomIter())
except Boom:
    pass
else:
    raise AssertionError("package fromlist")

# A failed import is not confused with the error being handled.
def forever():
    return forever()
for from_package in False, True:
    try:
        forever()
    except RecursionError:
        # The import must be the first operation in the handler.
        try:
            if from_package:
                from json import missing
            else:
                import _missing_accelerator
        except ImportError:
            continue
    raise AssertionError(from_package)

# Lazy annotations are evaluated by `hasattr`.
import abc, collections.abc, enum, typing
class Base(abc.ABC):
    pass
class Color(enum.Enum):
    RED = 1
def annotated(
    a: list[int] | None, b: None | Base, c: Color | Base, d: typing.Any | None,
    e: collections.abc.Callable[[int], str] | None,
):
    pass
assert issubclass(int, int | None) and issubclass(type(None), Base | None)
assert not issubclass(Color, Base | None) and not issubclass(str, int | None)
assert hasattr(annotated, "__annotations__") and len(annotated.__annotations__) == 5
for left, right in ((None, None), (1, None), (Base, 1), (list[int], "a")):
    try:
        left | right
    except TypeError:
        continue
    raise AssertionError((left, right))

# The checks above must leave the ordinary fallbacks alone.
assert getattr(slice(1), "missing", 7) == 7 and not hasattr(slice(1), "missing")
assert {*"ab"} == {"a", "b"} and {"a"}.issubset("abc")
for action in (
    lambda: 5 in 3, lambda: dict(3), lambda: sum(3), lambda: set(3), lambda: bytes([None]),
    lambda: {[]: 1}, lambda: ([],).__hash__(),
):
    # Also while another exception is being propagated.
    for body in (lambda: None, lambda: 1 / 0):
        try:
            try:
                body()
            finally:
                action()
        except TypeError:
            continue
        raise AssertionError("no TypeError")
assert "{:{:}}|{:{w:d}}".format(1, 5, 1, w=5) == "    1|    1"
try:
    "{:{:{}}}".format(1, 2, 3)
except ValueError as error:
    assert str(error) == "Max string recursion exceeded"
else:
    raise AssertionError("no error")
"#,
	);
}

#[cfg(unix)]
#[test]
fn set_operations_use_the_stored_hashes() {
	assert_script_passes(
		"set-operations",
		r##"import operator, time

log = []

class Key:
    def __init__(self, value):
        self.value = value
    def __hash__(self):
        log.append("hash")
        return hash(self.value)
    def __eq__(self, other):
        log.append("eq")
        return isinstance(other, Key) and self.value == other.value

# Elements are hashed when they are added, and never again.
a, b = {Key(1), Key(2)}, {Key(2), Key(3)}
frozen = frozenset(a)
sizes = {"and_": 1, "or_": 3, "sub": 1, "xor": 2, "iand": 1, "ior": 3, "isub": 1, "ixor": 2}
methods = "intersection union difference symmetric_difference issubset issuperset isdisjoint".split()
log.clear()
for left in (a, frozen):
    for name, size in sizes.items():
        assert len(getattr(operator, name)(left.copy(), b)) == size, name
        assert len(getattr(operator, name)(type(left)(left), frozenset(b))) == size, name
    for name in "eq ne le lt ge gt".split():
        assert getattr(operator, name)(left, b) is (name == "ne"), name
    for name in methods:
        getattr(left, name)(b)
    assert left == a and left <= a and left >= a
hash(frozen)
for name in ("update", "intersection_update", "difference_update", "symmetric_difference_update"):
    getattr(set(a), name)(b)
assert "hash" not in log, log

# An element whose hash has changed since is still the same element.
key = Key(5)
s = {key}
t = set(s)
key.value = 6
assert s == t and s <= t and s & t == s and not s - t and not s ^ t and len(s | t) == 1
s -= t
assert not s

# The result has the elements of the shorter set, or of the right one.
assert repr({1} & {1.0}) == "{1.0}" and repr({1} & {1.0, 2.0}) == "{1}"
assert repr({1, 2} & {1.0}) == "{1.0}" and repr({1, 2}.intersection([1.0])) == "{1.0}"
assert repr({1} | {1.0}) == "{1}" and repr({1, 2} - {2.0}) == "{1}"

# An iterable is read only as far as needed, also up to an error.
def read(*items):
    for item in items:
        seen.append(item)
        yield item

for method, items, count, result in [
    ("issubset", (2, 1, 3), 2, True),
    ("intersection", (2, 1, 3), 2, {1}),
    ("issuperset", (1, 2, 3), 2, False),
    ("isdisjoint", (2, 1, 3), 2, False),
]:
    seen = []
    assert getattr({1}, method)(read(*items)) == result, method
    assert len(seen) == count, (method, seen)
for method, left in [("difference_update", {2}), ("intersection_update", {1, 2}),
                     ("symmetric_difference_update", {1, 2})]:
    s, seen = {1, 2}, []
    try:
        getattr(s, method)(read(1, [], 2))
    except TypeError:
        pass
    else:
        raise AssertionError(method)
    assert s == left and len(seen) == 2, (method, s, seen)

# The first removal compares after an error, which must not disturb it.
class Failing(Exception):
    pass

def fail():
    yield Key(1)
    raise Failing

s = {Key(1), Key(2)}
try:
    s.difference_update(fail())
except Failing:
    pass
assert [key.value for key in s] == [2]

# The items of an iterable are not compared with each other, only looked up.
class Same(Key):
    __hash__ = Key.__hash__
    def __eq__(self, other):
        raise Failing

s = {7}
s.difference_update([Same(5), Same(5), 7])
assert not s and {7}.difference(read(Same(5), Same(5), 7)) == set()
assert not {7: 1}.keys() - [Same(5), Same(5), 7]

# An element is removed at once: no later item is compared with it, and one item
# removes only one of two elements that have become equal.
class Value(Key):
    def __hash__(self):
        return 1
    def __eq__(self, other):
        return self.value == other.value

class Fails(Value):
    __hash__ = Value.__hash__
    def __eq__(self, other):
        raise Failing

def equal_by_now():
    first, second = Value(1), Value(2)
    pair = {first: 0, second: 0}
    second.value = 1
    return pair

value = Value(1)
for more in ([], list(range(100, 120))):
    s = {value}
    s.difference_update([value, Fails(1)] + more)
    assert not s and not {value}.difference([value, Fails(1)] + more)
    assert not {value: 0}.keys() - ([value, Fails(1)] + more)
    pair = {Value(1), Value(2)}
    for element in pair:
        element.value = 1
    assert len(pair) == 2 and len(pair.difference([Value(1)] + more)) == 1
    assert not pair.difference([Value(1), Value(1)] + more)
    assert len(pair.symmetric_difference([Value(1)])) == len(pair ^ {Value(1)}) == 1

# The keys of a dict are compared again, but keep their hashes.
assert len(set(equal_by_now())) == len(frozenset(equal_by_now())) == 1
assert len({7}.symmetric_difference(equal_by_now())) == 2
key = Key(5)
d = {key: 0}
key.value = 6
assert len(d.keys() - [key]) == 1 and len(d.keys() | [key]) == len(d.keys() ^ [key]) == 2

try:
    set(1, 2)
except TypeError as error:
    assert str(error) == "set expected at most 1 argument, got 2"

# The operand whose `__eq__` runs does not depend on the sizes.
class Always(Key):
    __hash__ = Key.__hash__
    def __eq__(self, other):
        return True

class Never(Key):
    __hash__ = Key.__hash__
    def __eq__(self, other):
        return False

for extra in (0, 20):
    more = set(range(100, 100 + extra))
    for first, second in ((Always, Never), (Never, Always)):
        equal = first is Always
        left, right = {first(1)} | more, {second(1)} | more
        for op in (operator.isub, operator.ixor):
            result = op(left.copy(), right)
            assert not any(isinstance(x, first) for x in result) is equal, (extra, op, first)
        assert len(left.difference(list(right))) == (not equal)
        view = dict.fromkeys(right).keys()
        assert len(left - view) == (not equal)
        assert len(dict.fromkeys(left).keys() - right) == (not equal)
        assert len(left ^ view) == 2 * (not equal)
        assert len(dict.fromkeys(left).keys() ^ right) == 2 * (not equal)

# The argument is read before the receiver is, which that may change.
def changing():
    yield 3
    s.add(9)

s = {3, 5}
assert s.symmetric_difference(changing()) == {5, 9}

# Items are hashed as they are read, but the keys of a dict are not hashed again.
for call in (set, frozenset, set().union, lambda x: {1: 1}.keys() & x, lambda x: {1: 1}.keys() - x):
    seen = []
    try:
        call(read(1, [], 2, 3))
    except TypeError:
        pass
    else:
        raise AssertionError(call)
    assert len(seen) == 2, (call, seen)
d = {Key(1): 1}
log.clear()
for call in (set, frozenset, set().union, set().update, set().symmetric_difference, {1}.difference):
    call(d)
assert "hash" not in log, log

# A set finds the frozenset that is equal to it.
s = {frozenset([1, 2]), 5}
assert {2, 1} in s and {1} not in s and {1, 2} in frozenset(s)
s.discard({1, 2})
assert s == {5}

# Elements that a comparison adds meanwhile are kept.
class Adding(Key):
    __hash__ = Key.__hash__
    def __eq__(self, other):
        target.add("new")
        return Key.__eq__(self, other)

for name in ("difference_update", "symmetric_difference_update"):
    target = {Adding(value) for value in range(20)}
    getattr(target, name)({Adding(value) for value in range(10, 30)})
    assert "new" in target, name

# A set that another thread changes is seen in one state: it always has 0 or 1.
import threading

shared, done = {0, *range(10, 40)}, False
def swap():
    while not done:
        shared.add(1); shared.discard(0)
        shared.add(0); shared.discard(1)

thread = threading.Thread(target=swap)
thread.start()
try:
    both, neither = {0, 1}, set(range(10, 40))
    keys = dict.fromkeys(both).keys()
    end = time.perf_counter() + 1
    while time.perf_counter() < end:
        assert len(both.difference(shared)) < 2 and both.intersection(shared)
        assert len(both - shared) < 2 and len(keys - shared) < 2
        assert shared != neither and not shared <= neither and not neither.issuperset(shared)
        assert not both.isdisjoint(shared) and not shared.isdisjoint(both)
        for argument in ([0, 1], (0, 1), {0: 0, 1: 0}, keys):
            assert shared.intersection(argument) and not shared.isdisjoint(argument)
        assert shared & keys and keys & shared and not keys.isdisjoint(shared)
        copy = set(both)
        copy -= shared
        assert len(copy) < 2
        copy = {0, 1, 2}
        copy &= shared
        assert copy
finally:
    done = True
    thread.join()

# An element that another thread removes and adds again meanwhile is not lost.
other = set(range(300))
for _ in range(200):
    shared, started = set(range(300)), threading.Event()
    def readd():
        started.set()
        for _ in range(5):
            shared.discard(7); shared.add(7)
    thread = threading.Thread(target=readd)
    thread.start()
    started.wait()
    shared &= other
    thread.join()
    assert 7 in shared

# Large sets, which took minutes.
n = 100_000
a, b, items = set(range(n)), set(range(n // 2, n + n // 2)), list(range(n // 2, n + n // 2))
start = time.perf_counter()
for right in (b, items, frozenset(b)):
    assert len(a.intersection(right)) == n // 2
    assert len(a.difference(right)) == n // 2
    assert len(a.union(right)) == n + n // 2
    assert len(a.symmetric_difference(right)) == n
    assert not a.issubset(right) and not a.isdisjoint(right)
    for name, size in [("intersection_update", n // 2), ("difference_update", n // 2),
                       ("symmetric_difference_update", n)]:
        s = a.copy()
        getattr(s, name)(right)
        assert len(s) == size
assert a == set(range(n)) and a <= a | b and a.issuperset(range(n))
d, e = dict.fromkeys(range(5000)), dict.fromkeys(range(2500, 7500))
assert [len(x) for x in (d.keys() & e, d.keys() | e, d.keys() - e, d.keys() ^ e)] == [2500, 7500, 2500, 5000]
elapsed = time.perf_counter() - start
assert elapsed < 60, elapsed
print("ok")
"##,
	);
}

#[test]
fn cyclic_reprs_end_and_sets_survive_failing_hashes() {
	assert_script_passes(
		"pon-cycles-and-sets",
		r#"
import os, tempfile
from collections import deque
from types import MethodType, SimpleNamespace

queue = deque()
queue.append(queue)
assert repr(queue) == "deque([[...]])"
space = SimpleNamespace()
space.me = space
assert repr(space) == "namespace(me=namespace(...))"
class Plain:
    def method(self):
        pass
plain = Plain()
plain.d = plain.__dict__
assert repr(plain.__dict__) == "{'d': {...}}"
mapping = {}
mapping[1] = mapping.values()
assert repr(mapping) == "{1: dict_values([...])}"

class Key:
    armed = False
    def __init__(self, value):
        self.value = value
    def __hash__(self):
        if Key.armed and self.value == 7:
            raise RuntimeError
        return hash(self.value)
    def __eq__(self, other):
        return self.value == other.value

keys = {Key(value) for value in range(20)}
for action in (keys.pop, lambda: keys.remove(Key(3)), lambda: keys.discard(Key(4))):
    before = len(keys)
    Key.armed = True
    try:
        action()
    except RuntimeError:
        assert len(keys) == before
    Key.armed = False
    assert all(key in keys for key in keys)
for value in range(20):
    keys.discard(Key(value))
assert not keys
assert hash(((1, 2), ("a", None))) == ((1, 2), ("a", None)).__hash__()

# Removing an element does not hash the others, so they cannot interfere.
class Meddler:
    def __init__(self, value, action):
        self.value, self.action = value, action
    def __hash__(self):
        if Key.armed:
            self.action()
        return self.value
for action in (
    lambda: members.discard(0), lambda: members.clear(), lambda: members.add(len(members)),
):
    members = {0, 1, 2, 3}
    members.add(Meddler(16, action))
    members.add(100)
    Key.armed = True
    members.remove(1)
    Key.armed = False
    assert 1 not in members and 2 in members and len(members) == 5

# A comparison during a lookup may remove other elements.
class Hooked:
    hook = None
    def __init__(self, value):
        self.value = value
    def __hash__(self):
        return self.value
    def __eq__(self, other):
        hook, self.hook = self.hook, None
        if hook:
            hook()
        return self is other
def lookup(action):
    k0, k1, k3, k5, k7, first, second = map(Hooked, (0, 1, 3, 5, 7, 2, 2))
    members = {first}
    for element in (k3, k7, second):
        members.add(element)
    members.remove(k3); members.add(k1); members.remove(first); members.add(first)
    members.remove(k1); members.add(k3); members.remove(k3); members.add(k0)
    members.remove(k0); members.add(k5)
    first.hook = lambda: members.remove(k7)
    result = action(members, second)
    return result, sum(element is second for element in members)
assert lookup(lambda members, item: item in members) == (True, 1)
assert lookup(lambda members, item: members.add(item)) == (None, 1)
assert lookup(lambda members, item: members.remove(item)) == (None, 0)

# The receiver's elements survive while the argument is read.
import gc
class Text:
    def __init__(self, value):
        self.value = value
    def __hash__(self):
        return hash(self.value)
    def __eq__(self, other):
        return self.value == other.value
def clearing(receiver, wrap):
    receiver.clear()
    gc.collect()
    junk = [wrap(f"z{i}") for i in range(3000)]
    yield wrap("w")
    gc.collect()
    junk = [wrap(f"q{i}") for i in range(3000)]
    yield wrap("k5")
for method in (
    "issubset", "issuperset", "isdisjoint", "union", "intersection", "difference",
    "symmetric_difference", "symmetric_difference_update", "difference_update",
):
    receiver = {Text(f"k{i}") for i in range(50)}
    getattr(receiver, method)(clearing(receiver, Text))
import operator
for operation in operator.and_, operator.or_, operator.sub, operator.xor:
    receiver = {Text(f"k{i}"): 1 for i in range(50)}
    operation(receiver.keys(), clearing(receiver, Text))
pairs = {f"k{i}": 1 for i in range(50)}
assert not pairs.items().isdisjoint(clearing({}, lambda text: (text, 1)))

# Removed entries do not break probing.
model, members = {}, set()
for step in range(20_000):
    value = step * 7919 % 97 * 8
    if step * 31 % 5 < 2 or len(model) > 40:
        model.pop(value, None)
        members.discard(value)
    else:
        model[value] = None
        members.add(value)
    assert len(model) == len(members)
assert set(model) == members and all(value in members for value in model)
while members:
    value = members.pop()
    assert value not in members
    del model[value]
assert not model

from collections import defaultdict
class Factory:
    def __call__(self):
        pass
    def __repr__(self):
        return f"F({self.owner!r})"
factory = Factory()
factory.owner = defaultdict(factory)
assert repr(factory.owner) == "defaultdict(F(defaultdict(..., {})), {})"

method = plain.method
for _ in range(100_000):
    method = MethodType(method, plain)
assert method.__name__ == "method"

with tempfile.TemporaryDirectory() as root:
    path = os.path.join(root, "a", "b", "c")
    os.makedirs(path)
    os.makedirs(path, exist_ok=True)
    os.makedirs(os.path.join(root, "d", "e", "."))
    os.makedirs(os.path.join(root, "f", "g", ""))
    assert all(map(os.path.isdir, (path, f"{root}/d/e", f"{root}/f/g")))
    try:
        os.makedirs(path)
    except FileExistsError as error:
        assert error.filename == path
    else:
        raise AssertionError("no error")
"#,
	);
}

/// A thread waiting for an object's lock did not count as stopped. If the
/// lock's holder was stopped for a collection, both and the collector waited
/// forever.
#[test]
fn collections_do_not_wait_for_threads_that_wait_for_locks() {
	assert_script_passes(
		"pon-lock-waits",
		r#"
import threading
from collections import deque

class Key:
    def __init__(self, value): self.value = value
    def __eq__(self, other):
        [Key(1) for _ in range(3)]
        return self.value == other.value

def run(*functions):
    threads = [threading.Thread(target=f) for f in functions]
    for thread in threads: thread.start()
    for thread in threads: thread.join()

# The lock of a searched container is held during its comparisons.
def search(items):
    for _ in range(150):
        assert Key(40) not in items
for make in (deque, list):
    items = make(Key(i) for i in range(10))
    run(*[lambda: search(items)] * 4)

# A generator's lock is held while it runs, and unrelated objects share it.
def body():
    for i in range(50):
        [Key(1) for _ in range(3)]
        yield i
def drain():
    for _ in range(40): assert len(list(body())) == 50
def append():
    lists = [[] for _ in range(4000)]
    for i in range(8):
        for items in lists: items.append(i)
    assert all(len(items) == 8 for items in lists)
run(drain, append, append)
"#,
	);
}

/// Built-ins kept values in buffers the collector cannot see while they ran
/// Python code, so it could free the values too early.
#[test]
fn builtins_keep_collected_values_alive() {
	assert_script_passes(
		"pon-rooted-values",
		r#"
import gc, itertools, math, threading

def churn():
    gc.collect()
    [Item(-7) for _ in range(200)]
class Item:
    def __init__(self, value): self.value = value
    def __hash__(self): return self.value % 3
    def __eq__(self, other): churn(); return self.value == other.value
    def __lt__(self, other): churn(); return self.value < other.value
    def __gt__(self, other): churn(); return self.value > other.value
    def __add__(self, other): churn(); return Item(self.value + getattr(other, "value", other))
    __radd__ = __add__
    def __bool__(self): churn(); return self.value >= 0
    def __float__(self): churn(); return float(self.value)
    def __repr__(self): churn(); return f"I{self.value}"
def items(count, start=0): return (Item(start + i) for i in range(count))
def slow(count, start=0):
    for i in range(count):
        churn()
        yield Item(start + i)
def values(things): return sorted(thing.value for thing in things)
def pairs(count): return ((Item(i), Item(i)) for i in range(count))

ten = list(range(10))
assert sum(items(10)).value == 45
assert all(items(6)) and not any(Item(-1) for _ in range(6))
assert math.dist(items(3), items(3)) == 0.0 and math.hypot(*items(1, 3)) == 3.0
assert values(sorted(items(6))) == ten[:6] and max(items(6)).value == 5
assert values(set(items(5)) | set(items(10))) == ten
assert values(set(items(9)) - set(items(3))) == ten[3:9]
assert values(set(items(5)) ^ set(items(7))) == [5, 6]
assert set(items(5)) == set(items(5)) and dict(pairs(5)) == dict(pairs(5))
merged = dict(pairs(3))
merged.update(pairs(6))
assert values(merged) == values(merged.values()) == ten[:6]
assert values(dict(pairs(3)).keys() | items(6)) == ten[:6]
assert sorted(repr(set(items(3)))[1:-1].split(", ")) == ["I0", "I1", "I2"]
assert repr(list(items(3))) == "[I0, I1, I2]"
assert repr(dict(pairs(2))) == "{I0: I0, I1: I1}"
for group in zip(slow(4), slow(4), slow(4), strict=True): assert len(set(values(group))) == 1
for group in itertools.zip_longest(slow(3), slow(4), fillvalue=Item(3)):
    assert len(set(values(group))) == 1
assert list(map(lambda *all: len(set(values(all))), slow(4), slow(4))) == [1] * 4
assert [values(batch) for batch in itertools.batched(slow(4), 2)] == [[0, 1], [2, 3]]
assert [values(p) for p in itertools.product(slow(2), slow(2))] == [[0, 0], [0, 1], [0, 1], [1, 1]]
assert list(itertools.permutations([1, 2], 3)) == []

# Comparisons that change the container they search.
class Clears(Item):
    def __eq__(self, other): target.clear(); churn(); return False
for operation in (lambda: target.index(Item(9)), lambda: target.count(Item(9)),
                  lambda: Item(9) in target, lambda: target.remove(Item(9)),
                  lambda: target == [Item(9)] * 9):
    target = [Clears(i) for i in range(9)]
    try: assert not operation() or operation() == 0
    except ValueError: pass
target = [Item(1), Item(2)]
def replacement():
    target.append(Item(3))
    yield Item(0)
target[:1] = replacement()
assert values(target) == [0, 2, 3]

# Values held only by an object the collector does not trace, or by arguments
# that are still being collected.
class Mapping:
    def keys(self): return [f"k{i}" for i in range(3)]
    def __getitem__(self, key): churn(); return Item(5)
def keywords(first, **others): return first.value, [other.value for other in others.values()]
assert keywords(Item(1), z=Item(2), **Mapping()) == (1, [2, 5, 5, 5])
class Meta(type):
    def __new__(meta, name, bases, namespace, **keywords):
        cls = type.__new__(meta, name, bases, namespace)
        cls.keywords = values(keywords.values())
        return cls
    def __init__(cls, *args, **keywords): pass
class Made(metaclass=Meta, z=Item(2), **Mapping()): pass
assert Made.keywords == [2, 5, 5, 5]
alias = list["Node%d" % 3]
code = values.__code__.replace(co_name="name%d" % 5, co_consts=(None, "q%d" % 3))
churn(); churn()
assert alias.__args__ == ("Node3",) and repr(alias) == "list['Node3']"
assert code.co_name == "name5" and code.co_consts == (None, "q3")
def two():
    for name in "ab":
        churn()
        yield name, Item(1)
assert values(dict(two(), z=Item(2), y=Item(3)).values()) == [1, 1, 2, 3]
class Clearing:
    def __init__(self, text): self.text = text
    def __str__(self): error.args = (); churn(); return self.text
error = OSError(*map(Clearing, ("1", "two")))
assert str(error) == "[Errno 1] two", str(error)

# A comparison that changes the list: CPython orders and removes what is there
# by then.
class Edits:
    def __init__(self, edit, result): self.edit, self.result = edit, result
    def __eq__(self, other): self.edit(); return self.result
items = [Edits(lambda: items.__setitem__(0, 1), False)]
assert items < [2]
items = [Edits(lambda: items.pop(0), True), 10, 3, 4]
items.remove(10)
assert items == [3, 4] or items == [10, 3, 4], items

type Lazy = ["Lazy%d" % 1, Item(1)]
assert Lazy.__value__[0] == "Lazy1"
def make_alias(value):
    type Late = value
    return Late
late = [make_alias([Item(n)]) for n in range(5)]
churn(); churn()
assert Lazy.__value__[0] == "Lazy1" and Lazy.__value__[1].value == 1
assert [alias.__value__[0].value for alias in late] == list(range(5))

def annotated(n):
    def function(a: ["Note%d" % n]): pass
    return function
functions = [annotated(n) for n in range(5)]
churn(); churn()
assert [f.__annotations__["a"] for f in functions] == [["Note%d" % n] for n in range(5)]

# Lists of different lengths are unequal without comparing elements.
class Never:
    def __eq__(self, other): raise ValueError
assert [Never()] != [1, 2] and not [Never()] == [1, 2]

# The check for a dead reference and the removal are one step.
import _weakref, weakref
class Key:
    hashed = 0
    def __hash__(self):
        self.hashed += 1
        if self.hashed == 3: table[self] = weakref.ref(kept)
        return 7
kept, key = Item(1), Key()
def dead():
    return weakref.ref(Item(2))
table = {key: dead()}
churn(); churn()
assert table[key]() is None
key.hashed = 1
_weakref._remove_dead_weakref(table, key)
assert key.hashed == 2 and not table, (key.hashed, table)
class Table(dict): pass
table = Table()
table["a"] = dead()
churn(); churn()
_weakref._remove_dead_weakref(table, "a")
assert not table
try: _weakref._remove_dead_weakref(table, [])
except TypeError: pass
else: raise AssertionError

# A dict or set that changes during a lookup must not match a stale entry.
class Moves(Item):
    def __hash__(self): return 1
    def __eq__(self, other):
        global armed
        if armed:
            armed = False
            table.remove(first) if type(table) is set else table.pop(first)
            churn()
            table.add(twin) if type(table) is set else table.setdefault(twin, twin)
        return self.value == other.value
for make in (dict, set):
    armed = False
    first, twin = Moves(1), Moves(2)
    table = make()
    table.add(first) if make is set else table.setdefault(first, first)
    armed = True
    table.add(Moves(2)) if make is set else table.setdefault(Moves(2), None)
    assert len(table) == 1
class Counted(str):
    hashes = 0
    def __hash__(self): Counted.hashes += 1; return 5
{}.setdefault(Counted("a"))
assert Counted.hashes == 1

# Several threads can resume one generator; all but one get an error.
def body():
    while True: yield sum(range(300))
generator, results, errors = body(), [], []
def resume():
    for _ in range(300):
        try: results.append(next(generator))
        except ValueError as error: errors.append(str(error))
threads = [threading.Thread(target=resume) for _ in range(3)]
for thread in threads: thread.start()
for thread in threads: thread.join()
assert set(results) == {44850} and set(errors) <= {"generator already executing"}

# Lookups while another thread changes the container.
shared, numbers, done = {}, [], False
def change():
    global done
    for i in range(20_000):
        shared[i % 50] = i
        shared.pop((i + 7) % 50, None)
        numbers.append(i)
        if len(numbers) > 40: del numbers[:30]
    done = True
def read():
    while not done:
        shared.get(3), 3 in shared, shared.copy(), len(shared)
        numbers[:], 5 in numbers, numbers == [1], repr(numbers[-2:])
threads = [threading.Thread(target=target) for target in (change, read, read)]
for thread in threads: thread.start()
for thread in threads: thread.join()
assert done
"#,
	);
}

/// A fork while the background compiler had work made every collection wait for
/// that thread, which never stops.
#[cfg(unix)]
#[test]
fn collections_do_not_wait_for_the_background_compiler() {
	assert_script_passes(
		"pon-fork-compiler",
		r#"
import gc, os, threading, time
functions = {}
# All in one module, which makes the compilations slow.
exec("\n".join(f"def f{i}(x):\n s = 0\n for i in range(50): s += i * x\n return s"
               for i in range(300)), functions)
stop = False
def warm():
    for i in range(300):
        if stop: return
        function = functions[f"f{i}"]
        for _ in range(400): function(2)
def fork():
    start = time.monotonic()
    child = os.fork()
    if not child: os._exit(0)
    os.waitpid(child, 0)
    return time.monotonic() - start
thread = threading.Thread(target=warm)
thread.start()
end = time.monotonic() + 3
times = []
while thread.is_alive() and time.monotonic() < end: times.append(fork())
assert sorted(times)[-2] < 0.9, times
stop = True
thread.join()
# With no other Python thread, there is nothing to wait for.
assert min(fork() for _ in range(3)) < 0.9
gc.collect()
"#,
	);
}

#[test]
fn ranges_and_slices_have_no_limits() {
	assert_script_passes(
		"pon-extreme-ranges",
		r#"
import sys
low, high = -sys.maxsize - 1, sys.maxsize
for sequence in 'abc', b'abc', bytearray(b'abc'), [1, 2, 3], (1, 2, 3):
    assert sequence[::low] == sequence[2:], sequence
assert list(range(5, 0, low)) == [5] and len(range(5, 0, low)) == 1
assert list(range(high, low, low)) == [high, -1]
assert list(range(high - 2, high)) == [high - 2, high - 1]
assert list(range(low, high, high)) == [low, -1, high - 1]
assert len(range(high)) == high and range(high)[-1] == high - 1
everything = range(low, high)
assert everything[-1] == high - 1 and high - 1 in everything and everything
try: len(everything)
except OverflowError: pass
else: raise AssertionError('no OverflowError')
"#,
	);
}

#[test]
fn numbers_text_and_sequences_match_cpython_at_the_edges() {
	assert_script_passes(
		"pon-edge-cases",
		r#"
def raises(kind, call):
    try: call()
    except kind as error: return error
    raise AssertionError(f'no {kind.__name__}')

# Of two equally close shortest forms, the one with an even last digit.
assert repr(1.00000762939453125) == '1.0000076293945312'
assert repr(1000000.00048828125) == '1000000.0004882812'
assert format(1234.5, '.70000') == '1234.5' and len(format(0.1, '.70000f')) == 70002
assert len(format(0.1, '.70000e')) == 70006
assert raises(OverflowError, lambda: 1e200 ** 2).args == (34, 'Numerical result out of range')
raises(OverflowError, lambda: 10 ** 400 + 1j)
raises(ValueError, lambda: format(0.1, '.3_n'))
raises(ValueError, lambda: float('\x1c1'))
assert bool(2 ** 64) and not 'a\u01c5'.islower() and not 'A\u01c5'.isupper()

# An instance of a class derived from `float` has its value and methods.
class Metres(float):
    def __new__(cls, value, unit='m'):
        self = super().__new__(cls, value)
        self.unit = unit
        return self
    def __add__(self, other): return Metres(super().__add__(other), self.unit)
    __radd__ = __add__
    def __hash__(self): return 7
    def __float__(self): return 9.5
class Plain(float): pass
height = Metres(2.5, 'cm')
assert height + 1 == 3.5 == 1 + height and (1 + height).unit == 'cm' and type(height * 2) is float
assert hash(height) == 7 and float(height) == 9.5 and hash(Plain(1)) == 1 and {1: 2}[Plain(1)] == 2
assert repr(Plain('1.5')) == '1.5' and f'{Plain(1.5):.2f}' == '1.50' and Plain() == 0 and not Plain()
assert float.__sub__(height, 1) == 1.5 and (1.5).__add__('a') is NotImplemented
assert Plain(7) // 2 == 3 and divmod(Plain(7), 2) == (3, 1) and sorted([Plain(2), 1])[0] == 1
raises(OverflowError, lambda: int(Plain('inf')))
raises(TypeError, lambda: float(1, 2))

import functools, itertools, json, marshal, math
class Tens(float):
    def __init__(self, value, unit=None): self.unit = unit
    def __mul__(self, other): return 10
    __rmul__ = __radd__ = __mul__
    def __lt__(self, other): return True
    def __int__(self): return 7
    def __complex__(self): return 3j
    def __repr__(self): return 'not JSON'
    def __hash__(self): return super().__hash__()
class Ten(int): pass
assert math.prod([2.0, Tens(1)]) == 10 and list(itertools.accumulate([1.5, Tens(1)])) == [1.5, 10]
assert list(itertools.islice(itertools.count(1.5, Tens(1)), 2)) == [1.5, 10]
assert Tens(2, unit='m').unit == 'm' and '%d' % Tens(1) == '7' and b'%d' % Tens(1) == b'7'
assert complex(Tens(1)) == 3j and json.dumps([Tens(1)]) == '[1.0]' and hash(Tens(1)) == 1
assert sorted([1, 2], key=functools.cmp_to_key(lambda a, b: Tens(1))) == [2, 1]
raises(ValueError, lambda: marshal.dumps(Tens(1)))
class Text(str): pass
swapped = Plain(1.5)
swapped.__class__ = Tens
assert type(swapped) is Tens and swapped - 1 == 0.5
def swap(instance, cls): instance.__class__ = cls
raises(TypeError, lambda: swap(Plain(1), Ten))
raises(TypeError, lambda: swap(Text('a'), Plain))
class Own:
    def __hash__(self): return super().__hash__()
own = Own()
assert {own: 1}[own] == 1

# Operators on a set change it in place, and decline what is not a set.
group = shared = {1, 2}
group |= {3}
group &= {2, 3, 4}
group ^= {4}
group -= {2}
assert group is shared and shared == {3, 4}
group ^= group
assert group is shared and shared == set()
class Removes:
    def __init__(self, number): self.number = number
    def __hash__(self): return self.number
    def __eq__(self, other): return self is other
class Leaves(Removes):
    def __hash__(self):
        source.discard(first)
        return self.number
source, first = set(), Removes(9)
source = {Leaves(number) for number in range(1, 5)}
target = set()
source.add(first)
target |= source
assert len(target) == 5
# A loop over a set sees each element once, and an error if the size changes.
def visit(change):
    names = {'group': {1, 2, 3, 4}, 'seen': []}
    exec(f"for item in group:\n    seen.append(item)\n    {change}", names)
    return sorted(names['seen'])
for change in 'group -= {item}; group |= {item}', 'group.discard(item); group.add(item)':
    assert visit(change) == [1, 2, 3, 4], change
for change in 'group |= {item + 10}', 'group -= {item}', 'group.add(item + 10)', 'group.clear()':
    raises(RuntimeError, lambda: visit(change))
# Also when it is the next element that moves to the end.
letters = list('abcdefghij')
moves = set(letters)
order, seen = list(moves), []
for item in moves:
    seen.append(item)
    place = order.index(item) + 1
    if place < len(order):
        moves.discard(order[place])
        moves.add(order[place])
assert sorted(seen) == letters, seen
# Another thread may change a set that is read in one step.
import threading, time
shared, stop = set(range(300)), False
def mutate():
    number = 1000
    while not stop:
        shared.add(number)
        shared.discard(number)
        number += 1
thread = threading.Thread(target=mutate)
thread.start()
try:
    end = time.monotonic() + 0.5
    while time.monotonic() < end:
        assert len(list(shared)) in (300, 301)
        assert sorted(shared)[:300] == list(range(300))
        assert sum(shared) >= 44850
        assert len([*shared]) in (300, 301)
        try:
            for item in shared: break
        except RuntimeError: pass
finally:
    stop = True
    thread.join()
# An element is found by identity even if its hash has changed.
class Mutable:
    def __init__(self, number): self.number = number
    def __hash__(self): return self.number
moved = Mutable(1)
holds = {moved, Mutable(2)}
moved.number = 7
assert holds.issubset(holds) and len(holds.intersection(holds)) == 2
class Registry(dict): __hash__ = object.__hash__
registry = Registry()
assert {registry: 1}[registry] == 1
class Slotted(Text): __slots__ = 'slot',
raises(TypeError, lambda: swap(Text('a'), Slotted))
class Private:
    __slots__ = '__value',
    def __init__(self): self.__value = 3
    def read(self): return self.__value
assert Private().read() == 3 and '_Private__value' in vars(Private)
class Here: __slots__ = 'left', 'right'
class There: __slots__ = 'right', 'left'
moved = Here()
moved.left, moved.right = 1, 2
moved.__class__ = There
assert (moved.left, moved.right) == (1, 2)
class Fixed: __slots__ = 'left', 'right'
Fixed.left = property(lambda self: 5)
moved.__class__ = Fixed
assert (moved.left, moved.right) == (5, 2)
many = set(range(20000))
many &= {1, 2}
assert many == {1, 2}
named_set = type('set', (), {})
raises(TypeError, lambda: {1} | named_set())
class Joins:
    def __ror__(self, other): return 'joined'
assert {1} | Joins() == 'joined'
raises(TypeError, lambda: {1} & 5)
raises(TypeError, lambda: frozenset() - [1])

# Changes to an instance of a subclass are made in place.
class Bytes(bytearray): pass
data = same = Bytes(b'abc')
data += b'd'
data *= 2
data[0] = 65
data.reverse()
assert data is same and bytes(data) == b'dcbadcbA'
raises(TypeError, lambda: bytearray.copy(b'a'))
assert b'abc'.hex(':', bytes_per_sep=2) == '61:6263' and b'ab'.hex(bytes_per_sep=1) == '6162'

class Bad:
    def __index__(self): raise KeyError
class Times:
    def __rmul__(self, other): return 'times'
class List(list): pass
raises(KeyError, lambda: [1].__imul__(Bad()))
raises(KeyError, lambda: bytearray(b'a').__imul__(Bad()))
raises(ValueError, lambda: [1][Bad():0:0])
raises(TypeError, lambda: [1].__imul__(Times()))
items = same = List([1])
items *= 2
items += [2]
assert items is same and items == [1, 1, 2] and List([1]) * 2 == 2 * List([1]) == [1, 1]
class Both(Times):
    def __index__(self): return 2
for start in [1], (1,), 'a', b'a', bytearray(b'a'), List([1]), Bytes(b'a'):
    assert start * Both() == 'times'
    start *= Both()
    assert start == 'times'
assert list(Bytes(b'ab')) == [97, 98]
calls = []
class Declines:
    def __radd__(self, other): calls.append('radd'); return NotImplemented
def add(target): target += Declines()
raises(TypeError, lambda: add((1,)))
assert calls == ['radd']
class Broken:
    def __index__(self): calls.append('index'); raise KeyError
def repeat(target): target *= Broken()
for target in [1], List([1]), bytearray(b'a'):
    raises(KeyError, lambda: repeat(target))
assert calls == ['radd'] + ['index'] * 3
empty = bytearray()
empty *= 2 ** 62
assert empty == b''
raises(TypeError, lambda: 1.5 & 10 ** 400)
raises(TypeError, lambda: [1].index(1, None))
raises(TypeError, lambda: b'ab'.hex(bytearray(b':')))
raises(TypeError, lambda: bytearray.__iter__(5))
raises(TypeError, lambda: type('Mixed', (list, dict), {}))
raises(TypeError, lambda: type('Order', (list, List), {}))
assert b'0ab'.title() == b'0Ab' and 0j ** float('nan') == 0
class Money(int):
    def __add__(self, other): return Money(int(self) + int(other) + 100)
    def __rsub__(self, other): return 'rsub'
    def __lt__(self, other): return 'lt'
    def __eq__(self, other): return False
    __hash__ = int.__hash__
    def __neg__(self): return 'neg'
    def __abs__(self): return 'abs'
one = Money(1)
assert int(one + one) == 102 and int(one + 1) == 102 and 1 + one == 2 and one * 3 == 3
assert (1 - one, one < 5, 5 > one, -one, abs(one)) == ('rsub', 'lt', 'lt', 'neg', 'abs')
assert not one == 1 and one <= 1 and [one] == [one] and Money(1) not in [1]
class Loud(int):
    def __sub__(self, other): return super().__sub__(other)
    def __eq__(self, other): return super().__eq__(other)
    def __lt__(self, other): return int(self) > int(other)
    def __pow__(self, other, modulus=None): return super().__pow__(other, modulus)
    __hash__ = int.__hash__
assert Loud(5) - 2 == 3 and Loud(5) == Loud(5) and {Loud(5): 1}[5] == 1
assert Loud(5) ** 2 == 25 and pow(Loud(5), 2, 7) == 4 and Loud(5).real == 5
assert sorted(map(Loud, [1, 3, 2]), reverse=True) == [1, 2, 3]
class Same(int):
    def __eq__(self, other): return True
    __hash__ = int.__hash__
assert {Same(3)} | {6} == {3, 6} and not {Same(3)} <= {6} and {Same(3): []}.items() != {6: []}.items()
class Mixin:
    def __radd__(self, other): return 'mixin'
    def __rmul__(self, other): return 'mixin'
class Before(Mixin, int): pass
class After(int, Mixin): pass
assert 1 + Before(2) == 'mixin' and 1 + After(2) == 3 and [1] * After(2) == [1, 1]
class Grid(list):
    def __mul__(self, other): return 'mul'
grid = Grid()
grid *= range(2)
assert grid == 'mul'
grid = Grid()
grid += range(2)
assert grid == [0, 1]
class Shares:
    def __divmod__(self, other): return NotImplemented
    def __rdivmod__(self, other): return 'rdivmod'
assert divmod(100, 7.5) == (13.0, 2.5) and divmod(7, Shares()) == 'rdivmod'
try: divmod(7, 'a')
except TypeError: pass
else: raise AssertionError('divmod')
assert True.__and__(True) is True and bool.__or__(True, False) is True
class Greater:
    def __init__(self, value): self.value = value
    def __gt__(self, other): return self.value > other.value
assert [g.value for g in sorted(map(Greater, [1, 3, 2]), reverse=True)] == [3, 2, 1]
class Word(str):
    def __eq__(self, other): return True
assert Word('a') != Shares() and Word('a') == Shares()
class First:
    def __eq__(self, other): return type(self).__name__
class Second(First): pass
assert (First() == Second()) == 'Second'
class Pair(tuple): pass
assert {Pair((1, 2))} <= {1: 2}.items() and {1: [2]}.items() == {1: [2]}.items()
try: {1: [2]}.items() == {(1, 2)}
except TypeError: pass
else: raise AssertionError('unhashable')
class Hashed:
    def __init__(self, hash): self.hash = hash
    def __hash__(self): return self.hash
    def __eq__(self, other): return True
left, right = {1: Hashed(1)}.items(), {1: Hashed(2)}.items()
assert len(left & right) == 1 and left ^ right == set() and not left.isdisjoint(right)
assert {1: [2]}.items() ^ {1: [2]}.items() == set()
class Forwards:
    def __getattr__(self, name): return getattr(2, name)
class Refuses: __divmod__ = None
class Fails:
    def __divmod__(self, other): raise TypeError('mine')
for left, right in ((7, Forwards()), (Refuses(), Shares()), (Fails(), Shares())):
    try: divmod(left, right)
    except TypeError: pass
    else: raise AssertionError('divmod')
assert '\u07c0'.isdigit() and '\u07c0'.isdecimal() and int('\u07c0') == 0
assert '\u2460'.isdigit() and not '\u2460'.isdecimal() and '\u4e00'.isnumeric()
class Clears:
    act = None
    def __hash__(self): return 1
    def __eq__(self, other):
        act, Clears.act = Clears.act, None
        if act: act()
        return True
left, right = {Clears(): 1}, {Clears(): 1}
Clears.act = left.clear
assert left.items() ^ right.items() == set()
assert (7.5).__divmod__(2) == (3.0, 1.5) and (7.5).__divmod__('a') is NotImplemented
import array
class Buffer(bytearray):
    def __ne__(self, other): return super().__ne__(other)
assert not Buffer(b'a') != array.array('B', b'a')
class Key(str):
    def __eq__(self, other): return super().__eq__(other) if type(self) is Sub else 'key'
class Sub(Key): pass
assert (Sub('a') == Key('b')) is False and (Sub('a') == Key('a')) is True
raises(ValueError, lambda: format(1j, '.99999999999f'))
raises(TypeError, lambda: bytes.hex(sep=':'))
raises(TypeError, lambda: 10 ** 400 % 1j)

class Dict(dict):
    def __iter__(self): return iter(['custom'])
assert list(reversed(Dict({'a': 1, 'b': 2}))) == ['b', 'a']
assert list(reversed({'a': 1, 'b': 2}.items())) == [('b', 2), ('a', 1)]
"#,
	);
}

/// A signal handler could make a socket call go on with a descriptor that is
/// another file's by then, or did not run before the call ended.
#[cfg(unix)]
#[test]
fn interrupted_calls_behave_as_in_cpython() {
	assert_script_passes(
		"pon-interrupted-calls",
		r#"
import gc, io, signal, socket, tempfile, threading, time
big = b'x' * 10_000_000
def during(seconds, handler, call):
    signal.signal(signal.SIGALRM, lambda *_: handler())
    signal.setitimer(signal.ITIMER_REAL, seconds)
    try: return call()
    except Exception as error: return error
    finally: signal.setitimer(signal.ITIMER_REAL, 0)

# A handler closes the socket, and its descriptor goes to another one.
def replace():
    first.close()
    fresh.extend(socket.socketpair())
    for end in fresh: end.setblocking(False)
    fresh[0].send(b'private')
    fresh[1].send(b'private')
for timeout in None, 5:
    for call in (lambda: first.recv(10), lambda: first.recv_into(bytearray(10)),
                 lambda: first.recvfrom(10), lambda: first.sendall(big)):
        fresh = []
        first, second = socket.socketpair()
        first.settimeout(timeout)
        error = during(0.05, replace, call)
        assert isinstance(error, OSError) and error.errno == 9, (timeout, error)
        assert [end.recv(99) for end in fresh] == [b'private'] * 2

# The first part of the data is sent, the rest waits for a reader.
def fail(): raise KeyError
first, second = socket.socketpair()
assert isinstance(during(0.05, fail, lambda: first.sendall(big)), KeyError)

# The main thread keeps its place among the threads that wait for a lock.
lock, stop = threading.Lock(), False
def use():
    while not stop:
        with lock: time.sleep(0.02)
        time.sleep(0.001)
threads = [threading.Thread(target=use) for _ in range(6)]
for thread in threads: thread.start()
time.sleep(0.1)
for _ in range(5): assert lock.acquire(True, 5); lock.release()
stop = True
for thread in threads: thread.join()

# Readers over raw objects written in Python.
first, second = socket.socketpair()
second.sendall(b'one\ntwo\n')
second.close()
assert first.makefile('rb').readlines() == [b'one\n', b'two\n']
class Raw(io.RawIOBase):
    def readable(self): return True
    def readinto(self, buffer): raise KeyError
try: io.BufferedReader(Raw()).read(3)
except KeyError: pass
else: assert False
Raw.readinto = lambda self, buffer: 999_999
try: io.BufferedReader(Raw()).read(3)
except OSError: pass
else: assert False
class Packets(Raw):
    def __init__(self): self.packets = [b'one\ntwo\nth', b'ree\n', b'']
    def readinto(self, buffer):
        packet = self.packets.pop(0)
        buffer[:len(packet)] = packet
        return len(packet)
assert list(io.BufferedReader(Packets())) == [b'one\n', b'two\n', b'three\n']
assert list(io.TextIOWrapper(io.BufferedReader(Packets()))) == ['one\n', 'two\n', 'three\n']
reader = io.BufferedReader(Packets())
assert reader.read(3) == b'one' and reader.peek(1) == b'\ntwo\nth'
with tempfile.TemporaryDirectory() as directory:
    with open(directory + '/file', 'wb+') as file:
        file.write(b'0123456789')
        file.seek(2)
        file.peek(1)
        assert file.tell() == 2 and file.write(b'X') == 1 and file.read(1) == b'3'
        file.peek(1)
        assert file.seek(2, 1) == 6 and file.read() == b'6789'

# A finalizer can take a lock that waits for a thread stopped by the collection.
class Garbage:
    def __init__(self, lock): self.cycle, self.lock = self, lock
    def __del__(self):
        with self.lock: pass
for lock in threading.Lock(), threading.RLock():
    def use():
        with lock: pass
    for _ in range(5):
        lock.acquire()
        thread = threading.Thread(target=use)
        thread.start()
        time.sleep(0.01)
        for _ in range(3): Garbage(lock)
        lock.release()
        gc.collect()
        thread.join()
"#,
	);
}

/// A thread in a blocking system call held up every collection until the call
/// returned, and a lookup kept the container locked during `__eq__`.
#[cfg(unix)]
#[test]
fn blocked_threads_do_not_hold_up_others() {
	assert_script_passes(
		"pon-blocked-threads",
		r#"
import fcntl, gc, os, select, sys, tempfile, threading, time

def poll(fd):
    poller = select.poll()
    poller.register(fd, select.POLLIN)
    assert poller.poll()
    os.read(fd, 1)
def read_into(fd):
    buffer = bytearray(4)
    assert os.readinto(fd, buffer) == 1 and buffer == b"x\0\0\0"
def wait_ready(fd):
    assert select.select([fd], [], [])[0] == [fd]
    os.read(fd, 1)
def read_vectors(fd):
    buffers = [bytearray(0), bytearray(1), bytearray(2)]
    assert os.readv(fd, buffers) == 1 and buffers == [b"", b"x", b"\0\0"]
for call in lambda fd: os.read(fd, 1), read_into, read_vectors, poll, wait_ready:
    reader, writer = os.pipe()
    thread = threading.Thread(target=call, args=(reader,))
    thread.start()
    time.sleep(0.05)
    gc.collect()
    os.write(writer, b"x")
    thread.join()

with tempfile.TemporaryDirectory() as directory:
    path = os.path.join(directory, "lock")
    first, second = (os.open(path, os.O_RDWR | os.O_CREAT) for _ in range(2))
    fcntl.flock(first, fcntl.LOCK_EX)
    thread = threading.Thread(target=fcntl.flock, args=(second, fcntl.LOCK_EX))
    thread.start()
    time.sleep(0.05)
    gc.collect()
    fcntl.flock(first, fcntl.LOCK_UN)
    thread.join()
    os.close(first)
    os.close(second)

reader, writer = os.pipe()
pid = os.fork()
if pid == 0:
    os.read(reader, 1)
    os._exit(3)
thread = threading.Thread(target=lambda: statuses.append(os.waitpid(pid, 0)[1]))
statuses = []
thread.start()
time.sleep(0.05)
gc.collect()
os.write(writer, b"x")
thread.join()
assert os.waitstatus_to_exitcode(statuses[0]) == 3

# A forked child does not wait for the threads it left behind.
reader, writer = os.pipe()
busy, stop = threading.Event(), False
def spin():
    busy.set()
    while not stop: pass
threads = [threading.Thread(target=os.read, args=(reader, 1)), threading.Thread(target=spin)]
for thread in threads: thread.start()
busy.wait()
for _ in range(10):
    pid = os.fork()
    if pid == 0:
        gc.collect()
        os._exit(4)
    assert os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) == 4
stop = True
os.write(writer, b"x")
for thread in threads: thread.join()

# They count as finished there. So does one that blocks in a socket call, for
# which neither a fork nor a collection has to wait.
import _thread, socket
server = socket.create_server(("127.0.0.1", 0))
served = []
def serve():
    connection, _ = server.accept()
    while part := connection.recv(10): served.append(part)
    connection.close()
thread = threading.Thread(target=serve)
thread.start()
time.sleep(0.05)
gc.collect()
pid = os.fork()
if pid == 0:
    assert not thread.is_alive() and _thread._count() == 1
    thread.join()
    threading._shutdown()
    with socket.create_connection(server.getsockname()) as client: client.sendall(b"hi")
    os._exit(5)
assert os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) == 5
thread.join()
assert served == [b"hi"]

# The forking thread is the child's main thread and handles its signals. The
# child can use a lock that threads of the parent wait for, and compile.
import signal
compiling, stop = True, False
def compile_much():
    source = "\n".join(f"def f{i}(x): return [x + {i} for _ in range(3)]" for i in range(60))
    while not stop: exec(source, {})
def child(held):
    got = []
    signal.signal(signal.SIGUSR1, lambda *_: got.append(1))
    os.kill(os.getpid(), signal.SIGUSR1)
    while not got: time.sleep(0.001)
    assert held.locked() and not held.acquire(False)
    exec("def f(x): return x + 1\nassert f(1) == 2", {})
    held.release()
    waiter = threading.Thread(target=held.acquire)
    waiter.start()
    waiter.join()
def fork_much():
    held = _thread.allocate_lock()
    held.acquire()
    def poll():
        while not stop: held.acquire(True, 0.0005)
    def wait(): held.acquire()
    others = [threading.Thread(target=target) for target in (compile_much, poll, poll, wait)]
    for other in others: other.start()
    for _ in range(10):
        pid = os.fork()
        if pid == 0:
            try: child(held)
            except BaseException as error: os.write(2, repr(error).encode()); os._exit(1)
            os._exit(6)
        exits.append(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
    held.release()
exits = []
thread = threading.Thread(target=fork_much)
thread.start()
while len(exits) < 10 and thread.is_alive(): time.sleep(0.01)
stop = True
thread.join()
assert exits == [6] * 10, exits

# A signal handler runs, and can raise, while a socket call blocks.
def interrupt(*_): raise InterruptedError
signal.signal(signal.SIGALRM, interrupt)
signal.setitimer(signal.ITIMER_REAL, 0.05)
try: server.accept()
except InterruptedError: pass
else: raise AssertionError("accept was not interrupted")

# A buffer that is resized while data is awaited stays allocated.
left, right = socket.socketpair()
buffer = bytearray(1 << 16)
thread = threading.Thread(target=left.recv_into, args=(buffer,))
thread.start()
time.sleep(0.05)
buffer.clear()
junk = [bytearray(1 << 16) for _ in range(20)]
right.sendall(b"x" * (1 << 16))
thread.join()
assert not any(any(part) for part in junk)

# A full stdout does not keep errors from being reported.
out, full = os.pipe()
errors, stderr = os.pipe()
pid = os.fork()
if pid == 0:
    os.dup2(full, 1)
    os.dup2(stderr, 2)
    threading.Thread(target=print, args=("x" * 1000000,), daemon=True).start()
    time.sleep(0.1)
    sys.excepthook(ValueError, ValueError("reported"), None)
    os._exit(7)
assert os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) == 7
assert b"reported" in os.read(errors, 1000)

# Writing in parts, and through several buffers.
reader, writer = os.pipe()
os.set_blocking(writer, False)
data = memoryview(bytearray(bytes(range(256))) * (3 << 12))
received = []
def receive():
    while part := os.read(reader, 1 << 16): received.append(part)
thread = threading.Thread(target=receive)
thread.start()
left = data
while left:
    try: left = left[os.write(writer, left):]
    except BlockingIOError: time.sleep(0.0005)
os.set_blocking(writer, True)
assert os.writev(writer, [b"a", bytearray(b"bc"), memoryview(b"d")]) == 4
os.close(writer)
thread.join()
assert b"".join(received) == bytes(data) + b"abcd"

class Waits:
    def __hash__(self): return 1
    def __eq__(self, other):
        global waiting
        waiting = True
        while not written: pass
        return False
for lookup in (lambda: table.get(Waits()), lambda: Waits() in table, lambda: Waits() in {Waits()}):
    table, written, waiting = {}, True, False
    table[Waits()] = 1
    written = False
    def write():
        global written
        while not waiting: time.sleep(0.001)
        table["key"] = 1
        written = True
    thread = threading.Thread(target=write)
    thread.start()
    lookup()
    thread.join()

# A message is sent whole.
import socket
first, second = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
for end in first, second:
    for option in socket.SO_SNDBUF, socket.SO_RCVBUF:
        end.setsockopt(socket.SOL_SOCKET, option, 4 << 20)
first.setblocking(False)
size = (1 << 20) + 5000
try: sent = os.write(first.fileno(), bytearray(size))
except OSError: pass # The system does not allow so large a buffer.
else: assert sent == size == len(second.recv(size * 2))

# Writes during a comparison do not make the lookup start over for good.
class Slow:
    compared = 0
    def __init__(self, value): self.value = value
    def __hash__(self): return 1
    def __eq__(self, other):
        Slow.compared += 1
        time.sleep(0.003)
        return self.value == other.value
for table in {Slow(1): 1, Slow(2): 2}, {Slow(1), Slow(2)}:
    Slow.compared, done = 0, False
    def change():
        number = 10
        while not done:
            number += 1
            if isinstance(table, dict): table[number] = 1; del table[number]
            else: table.add(number); table.discard(number)
            time.sleep(0.0005)
    thread = threading.Thread(target=change)
    thread.start()
    assert Slow(3) not in table and Slow(2) in table
    done = True
    thread.join()
    assert Slow.compared <= 20, Slow.compared
"#,
	);
}
