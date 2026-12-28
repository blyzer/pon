# Pon garbage-collection and threading contract

This document records current runtime invariants for object allocation,
generated-code roots, and stop-the-world collection in the no-GIL runtime. It
does not claim that every operation or native extension is fully free-threaded.
See [ADR 0003](../adr/0003-no-gil-gc-coordination.md) for the architectural
direction and [`capi.md`](capi.md) for C-extension ownership rules.

## Object and immediate-value rules

The exact tagged-value encoding and normalization obligations are specified by
the [value representation contract](value-representation.md).

- Heap objects use a common `PyObjectHeader` with `ob_type` and `gc_meta`; the
  metadata is not a reference count.
- Heap allocations are aligned for the low-bit tagging scheme. Small integers
  in `[-2^62, 2^62 - 1]` may be encoded as immediate values in the
  pointer-shaped ABI slot.
- Tagged values are bit patterns, not addresses. Check the tag before pointer
  classification, dereference, or GC-root processing; handle `NULL` according
  to the helper contract before interpreting tags.
- C extensions that retain an object use the C API pin/unpin rules; ordinary
  Rust or generated-code references must use the runtime's root mechanisms.

## Collection and root coordination

The current collector is a stop-the-world tracing collector. Small allocations
are served from 64 KiB spans in 16-byte size classes up to 1 KiB; larger
objects are tracked as individual allocations. Mutators poll the stop request
at generated-code safepoints and around relevant blocking waits. The collector
waits for participating threads to publish a GC-safe state before tracing and
resumes them afterward.

Roots can come from explicit runtime root sources and stack information. The
baseline JIT tier registers precise Cranelift stack maps for its frames. Tier-1,
AoT and native frames are scanned conservatively, with a register flush at the
safepoint.
Foreign frames and temporary runtime values must not disappear from the root
set while a collection can occur.

```mermaid
sequenceDiagram
    participant M as Mutator or generated code
    participant T as Thread/root registry
    participant G as pon-gc collector
    M->>T: publish roots or reach safepoint
    G->>T: request global stop
    T-->>G: participating mutators acknowledged
    G->>G: trace roots and sweep heap
    G-->>M: clear stop request and resume
```

## Thread-safety boundary

- The runtime does not rely on a process-wide GIL to serialize Python execution.
- GIL-named compatibility APIs do not provide mutual exclusion.
- This does not mean arbitrary Python-level shared-state operations or
  third-party native extensions are safe under concurrent calls; they need
  their own synchronization and qualification.
- Changes to allocation, object layouts, stack maps, runtime callbacks,
  blocking waits, or thread registration must be reviewed together with root
  publication and stop-handshake behavior.
- The `ft-stress` suite is evidence for its tested paths only; it is not a
  substitute for package-level thread-safety tests.

## Source of truth

- `pon-gc/src/lib.rs` — heap organization, tracing, allocation, and root APIs.
- `pon-gc/src/handshake.rs` — stop-request protocol and phases.
- `pon-runtime/src/object.rs` and `tag.rs` — object header and immediate tags.
- `pon-runtime/src/stackmap.rs`, `thread.rs`, `thread_state.rs`, and
  `sync.rs` — generated-code roots and runtime thread integration.
- `pon-runtime/src/capi/` — C-held references and the separate extension
  boundary.
- `scripts/gate.sh` and `pon-conformance` — current free-threaded stress gate.
