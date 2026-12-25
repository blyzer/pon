# GC diagnostics: `PON_GC_STATS`

`PON_GC_STATS` makes the runtime print a heap census and a root-retention report to stderr after every collection. It is meant for long-running embedders and for chasing memory growth that `valgrind` cannot see: objects pinned by the leaked-box root registries (`pon-runtime/src/gcroot.rs`) are still reachable at exit, so they never show up as leaks.

| Value | Output |
| --- | --- |
| unset, empty or `0` | nothing |
| `1` (or any other value) | one line per collection: heap objects and bytes, named-registry holders, and the distinct objects they pin |
| `2` | the line above, plus the top 12 heap types by bytes and a per-registry table |

```sh
PON_GC_STATS=2 pon run script.py 2> gc.log
```

Level 1 looks like:

```
[pon-gc #3] heap 120113 objects 2.3 MiB (large 4, est. live 2.1 MiB) | named root registries 10000 holders pin 10000 objects 468.8 KiB (lower bound)
```

## Reading it

- **holders** is how many leaked boxes a registry family has ever registered. It never shrinks.
- **pin** is how many distinct GC objects those boxes currently reference. A holder count that tracks your loop counter, with the same number of pinned objects, means each iteration leaves a permanent root behind.
- The pinned figures are a **lower bound**. Only registries created with `RootRegistry::named` are counted. Leaked boxes that are rooted some other way, or not at all, do not appear.
- Floats, complex numbers, bytes, wide integers, memoryviews and most native iterators (`range`, `map`, `filter`, `zip`, `enumerate`, `itertools`, `str` iterators, `cmp_to_key` keys, `os.walk`, t-strings) and `collections.deque` are **GC allocations**, not registered leaked boxes. They show up in the `heap by type` table (layout names such as `PyItertoolsChain`, `PyStrIter`, `deque`), are reclaimed once unreferenced, and add no registry holders. The registry table is empty unless something still allocates a leaked box and registers it.

## Cost

Enabling it is not free. Every collection takes the heap lock and walks every span for the census, and replays every registry entry a second time. On a large heap with frequent collections this is a measurable slowdown. Use it to investigate, not as a default.

## Adding a native object that holds GC references

Allocate it with `crate::gcroot::alloc_traced(value)`, with a `HeldRoots` impl that reports each field the object holds. The value lives on the GC heap, its fields are traced like any other object's, and it is reclaimed (dropping any Rust-owned fields) once nothing references it. The layout must start with a `PyObjectHeader`. If it owns heap memory that other objects point into, make sure nothing keeps a raw pointer to it after it is collected.

Use a leaked box plus `RootRegistry::named("family_name")` only when the object has to be immortal. Register allocations with `REGISTRY.register::<T>(ptr)`; `register` takes `&'static self`, so a registry that does not live for the whole process does not compile. Every registered box is pinned, and so is everything it references, for the life of the process.

When you add a `TYPE_ID_*` constant, add it to `TYPE_NAMES` in `pon-runtime/src/gcstats.rs`; the `type_names_match_every_type_id_constant` test fails until you do.

## Finding missing roots

Retention is only half of the memory story. The opposite bug is an object the collector frees while Rust or generated code still uses it. Two switches make that deterministic instead of an occasional crash after minutes:

- `PON_GC_STRESS=N` forces a collection on every N-th call or loop iteration (`1` collects on every one). Use a large N first (1000) and work down. Anything slower than a few minutes at N=10 is usually just the cost of collecting often.
- `PON_GC_POISON=1` overwrites every swept small-object slot with `0xDB` bytes. A use-after-free then dereferences `0xDBDBDBDBDBDBDBDB` and faults at the offending access, so a debugger backtrace names the holder that was missing from the root set.

Use them together on a debug build, and compare the output with a run without them:

```sh
PON_GC_POISON=1 PON_GC_STRESS=100 pon run script.py
```

A wrong value or a `0xdbdb...` fault means some holder keeps a GC pointer where the collector cannot see it (a leaked `Box`, a native registry, a Rust `Vec`). The usual fix is to allocate the holder on the GC heap with a trace function (see `types/cell.rs` and `types/classmethod.rs`) or to register it with a `RootRegistry`.

Large blocks are not poisoned, only small-object spans.

`scripts/gc-stress/run.sh path/to/pon [periods...]` runs 25 small cases (regex match/pattern/iterator objects, `csv`, `itertools`, `functools`, `collections`, `super`/`property`, generators, bound methods and the rest) under `PON_GC_POISON=1` at each period and compares every case's output with CPython's. Each case builds a value, forces collections, then uses the value. Add a case to `scripts/gc-stress/cover.py` when you add a type that holds GC pointers outside the GC heap.

## Memory outside the GC heap

The heap census counts GC blocks only. List and dict backing buffers, the leaked boxes behind types, namespaces and iterators, and interpreter tables live in the system allocator and never appear in it, so a process can sit at several GiB while the census reports a few hundred MiB.

Every collection report therefore gets a line with the process totals from `/proc/self/status`:

```
[pon-gc #6] process VmSize 3.9 GiB VmRSS 3.4 GiB VmHWM 3.6 GiB | malloc not counted (build with --features alloc-stats)
```

To count the system allocator too, build with the feature, which registers a counting global allocator from process start (an allocator cannot read an environment variable without allocating, so it is a build-time switch and normal builds pay nothing):

```sh
cargo build --release -p pon --features alloc-stats
PON_GC_STATS=2 target/release/pon run script.py 2> gc.log
```

The same line then reports live bytes, the number of live allocations and the peak, and level 2 adds a size histogram:

```
[pon-gc #6] process VmSize ... | malloc live 2.9 GiB in 41000000 allocations (peak 3.4 GiB)
  malloc live by size class (largest first, outside the GC heap):
      512.0 KiB - 1023.9 KiB   2400 allocations   1.5 GiB
```

Compare `malloc live` with the heap census: the difference is memory the collector cannot see. Many large allocations point at list/dict storage that the program legitimately holds. Millions of small ones point at leaked boxes. The counters are per allocation size, not per owner, so they say how much and what shape, not which type.

## Who owns the malloc memory

The size-class histogram says how much memory the system allocator holds, not
who asked for it. A build with `--features alloc-stats` also samples allocation
sites: every `PON_ALLOC_SAMPLE_KIB` KiB of allocation (default 256, `0` turns it
off) it records the call stack and follows the block until it is freed. Each
sample stands for that many bytes, so a site's live total is an estimate that
adds up to the counted total (about 1524 MiB sampled against 1.5 GiB counted in
a `test_collections` run).

`PON_GC_STATS=2` prints the twelve largest live sites as `module+0xoffset`
frames. For the full picture set `PON_ALLOC_SITES_FILE=sites.txt`; every report
overwrites the file with all live sampled stacks. Resolve it with a binary that
keeps symbols:

```sh
CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
    cargo build --release -p pon --features alloc-stats
PON_GC_STATS=2 PON_ALLOC_SITES_FILE=sites.txt pon run script.py 2> stats.txt
scripts/gc-stress/alloc-sites.py path/to/pon stats.txt        # the top-12 table, resolved
scripts/gc-stress/alloc-sites.py path/to/pon sites.txt --by leaf    # summed by allocating function
scripts/gc-stress/alloc-sites.py path/to/pon sites.txt --by caller  # by it and its caller
```

Reading the roll-up: blocks that come from the GC heap show up under the
function that happened to need a new 64 KiB span (`alloc_unicode_storage`,
`pon_make_function`, `new_bound_method`, and so on), so they say which code
allocates objects, not which code leaks. A site that is one very large sample
is usually a growing table, and is the first thing to check for retention.
