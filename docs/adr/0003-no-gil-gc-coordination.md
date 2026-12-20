# 0003 — Coordinate runtime threads without a process-wide GIL

- Status: Accepted (retrospective record; free-threaded hardening is ongoing)
- Date: 2026-12-19

## Context

The history explicitly records a no-GIL runtime foundation and native
free-threading work (`e5ba737`, `9b23739`, and `1146a4f`). The current runtime
uses GC safepoint handshakes and thread/root tracking; the README says
no-GIL/free-threaded hardening remains active work. Pon's C API compatibility
calls named `PyGILState_*` do not establish a mutual-exclusion lock.

## Decision

1. Do not use a process-wide Python GIL as the serialization mechanism for
   runtime execution.
2. Make thread registration, runtime synchronization, root publication, and
   GC safepoints explicit. A collector may request a stop and must wait for
   participating mutators to reach a safe state before tracing and sweeping.
3. Treat GIL-named C API functions as compatibility operations only; callers
   must not infer that they serialize access to Python objects.
4. Treat no-GIL execution and native-extension safety as separate claims.
   Rebuilding an extension against Pon's headers is not evidence that the
   extension is safe under concurrent calls.

## Consequences

- Shared runtime state and object mutation need explicit synchronization or
  another documented ownership rule.
- Generated code, native waits, callbacks, and foreign frames must preserve
  roots and participate in the runtime's stop protocol where required by the
  current GC contract.
- GC and thread stress tests are required for changes that affect roots,
  allocation, safepoints, thread registration, or native calls.
- This decision describes the runtime direction, not a claim that every Python
  operation, extension, or supported platform is fully hardened. The current
  implementation and its proof limits are in the
  [GC and threading contract](../contracts/gc-threading.md).

## Evidence and implementation map

- `pon-gc/src/handshake.rs` implements stop-request phases and mutator
  handshakes; `pon-runtime/src/thread.rs`, `thread_state.rs`, `stackmap.rs`,
  and `sync.rs` connect threads, roots, and generated code.
- `pon-runtime/src/object.rs` reserves GC metadata in the object header rather
  than storing a CPython reference count.
- `pon-conformance` includes the `ft-stress` suite; the standing gate is
  `scripts/gate.sh`.
- The [historical code-change map](../codebase/historical-change-map.md)
  distinguishes this durable concurrency direction from the incremental
  allocator, stack-map, and synchronization commits that implement it.