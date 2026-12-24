# Contracts

Contracts state current, testable invariants. Each should identify its owning
source areas, edge cases and negative guarantees, and the relevant regression
or conformance gates. A durable contract change requires an ADR before the
implementation change; see the [ADR rules](../adr/README.md).

| Contract | Scope |
| --- | --- |
| [Native C-extension contract](capi.md) | Pon-header source rebuilds, custom function tables, object/type translation, GC pinning, loading, and current non-claims. |
| [Generated-code runtime ABI](runtime-abi.md) | Shared JIT/AoT helper boundary, object-value conventions, error sentinels, and ABI change rules. |
| [Value representation](value-representation.md) | Tagged immediate integers in pointer-shaped slots, heap classification, helper normalization, GC filtering, and limits. |
| [JIT tier-up and OSR](jit-tiering.md) | Current hotness/state policy, background compilation, install/fallback behavior, OSR transfer, and deoptimization backoff. |
| [GC and threading](gc-threading.md) | Object/tag rules, roots, collector handshake, no-GIL boundary, and current stress-test limits. |
| [Ahead-of-time builds](aot.md) | Static module closure, linking, dynamic-code opt-in, skipped modules, and qualification. |
| [Conformance evidence](conformance.md) | Pinned differential environment, JIT/AoT floors, gate composition, and claims the tests do not establish. |
| [Native OS and POSIX](native-os-posix.md) | Current host filesystem/process APIs, fd-relative capability metadata, `stat_result`, `os.popen` limits, and platform caveats. |
| [Source-distribution build contract](package-building.md) | Current sdist-to-wheel flow, PEP 517 hooks, build isolation, caching, and the exact Flit fixture bridge. |

The generated-code/embedder ABI is documented separately by
[`pon-abi/src/lib.rs`](../../pon-abi/src/lib.rs) and
[`pon-runtime/src/abi.rs`](../../pon-runtime/src/abi.rs); it is not the
CPython-named extension API described here.
