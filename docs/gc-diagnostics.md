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
- **pin** is how many distinct GC objects those boxes currently reference. A holder count that tracks your loop counter, with the same number of pinned objects, means each iteration leaves a permanent root behind. At the time of writing the `str` iterator does this (`PyStrIter` never clears its source, even once exhausted).
- The pinned figures are a **lower bound**. Only registries created with `RootRegistry::named` are counted. Leaked boxes that are rooted some other way, or not at all, do not appear.

## Cost

Enabling it is not free. Every collection takes the heap lock and walks every span for the census, and replays every registry entry a second time. On a large heap with frequent collections this is a measurable slowdown. Use it to investigate, not as a default.

## Adding a registry

Declare it as a `static` with `RootRegistry::named("family_name")` and register allocations with `REGISTRY.register::<T>(ptr)`. `register` takes `&'static self`, so a registry that does not live for the whole process does not compile.

When you add a `TYPE_ID_*` constant, add it to `TYPE_NAMES` in `pon-runtime/src/gcstats.rs`; the `type_names_match_every_type_id_constant` test fails until you do.
