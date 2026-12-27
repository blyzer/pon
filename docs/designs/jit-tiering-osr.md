# JIT tier-up and OSR lifecycle

Status: current source-oriented design map, not a new compiler architecture or
a performance report. The runtime and JIT source remain authoritative. See
[ADR 0006](../adr/0006-feedback-driven-tiering-and-osr.md) and the
[JIT-tiering contract](../contracts/jit-tiering.md).

## Lifecycle

```mermaid
flowchart TD
    T0[Tier-0 function call or loop backedge] --> H[Runtime increments hotness]
    H --> Q{"Threshold crossed and hook installed (PON_OPTIMIZE)?"}
    Q -->|No| T0
    Q -->|Yes| C[CAS function state to queued]
    C --> P[Snapshot feedback, pin function, capture IR identity]
    P --> W{PON_SYNC_TIERUP non-empty?}
    W -->|No| B[Single background compiler thread]
    W -->|Yes| S[Compile synchronously]
    B --> I[Clone IR, infer types, plan, compile]
    S --> I
    I --> R{Tier-1 usable and state still queued?}
    R -->|No| F[Keep tier-0 entry; disable or retire request]
    R -->|Yes| U[Publish tier-1 dispatch and retain code owner]
    U --> O{Matching OSR header and live set fits 16 slots?}
    O -->|Yes| E[Publish OSR entry]
    O -->|No| N[Use tier-1 on later function entries]
    E --> D{Repeated guard deopts?}
    N --> D
    D -->|64 in epoch| A[Reset to tier-0 and increase retry backoff]
    A -->|Epoch reaches 8| X[Disable further tier-up]
```

The runtime intentionally does not depend on the concrete JIT implementation:
it exposes opaque tier-up and root hooks. The JIT owns the compiler thread,
compiled modules, and installation. This keeps the baseline runtime path
available if tier-up is disabled, deferred, ineligible, or fails.

## Current gates and transfer shape

| Concern | Current implementation | Source |
| --- | --- | --- |
| Entry/loop thresholds | 16 calls; 10,000 loop backedges | `pon-runtime/src/abi.rs` |
| Request ownership | Atomic queued state; feedback snapshot; GC-visible pin until request retires | `pon-runtime/src/abi.rs`, `pon-jit/src/tierup.rs` |
| Compilation | One worker per driver by default; optional synchronous mode; clone registered IR before inference | `pon-jit/src/tierup.rs` |
| Installation/failure | Install only from queued state; keep tier-0 on compile failure/ineligibility | `pon-jit/src/tierup.rs` |
| OSR | Loop-header-specific entry; boxed local/live-value transfer; maximum 16 slots | `pon-jit/src/tierup.rs`, `pon-codegen/src/baseline/control.rs` |
| Deopt backoff | Reset after 64 transfers; retry threshold grows by epoch; disable after epoch 8 | `pon-runtime/src/abi.rs` |

The exact state, threshold, and transfer-buffer rules are maintained in the
[JIT-tiering contract](../contracts/jit-tiering.md); this table is a navigation
map, not a second source of truth.

## Failure and correctness properties

- Feedback narrows optimization planning but is not proof of a runtime type;
  tier-1 guards remain responsible for invalidating assumptions.
- Queue contention, driver shutdown, missing registered IR, a compile error,
  or an oversized OSR live set must not make the baseline entry unusable.
- GC must see the queued function while the background thread holds its raw
  pointer. Installed executable modules remain alive while their entries can
  be dispatched.
- An OSR transfer must use the same local/live-value ordering on the producer
  and consumer sides. If the matching entry is absent, baseline execution
  continues rather than entering a different loop header.
- A tier-1 deoptimization returns dispatch to tier 0 before another optimizing
  attempt; repeated misses increase the threshold or eventually disable
  recompilation.

## Tests and extension points

The primary implementation/test seam is `pon-jit/src/tierup.rs`; baseline OSR
buffer emission is in `pon-codegen/src/baseline/control.rs`; tier counters,
state, OSR lookup, and deopt accounting are in `pon-runtime/src/abi.rs` and
`pon-runtime/src/object.rs`. Existing tier-up tests exercise the compile,
OSR-install, failure, and backoff paths. Add regression coverage at these
seams before changing thresholds, state transitions, OSR layout, or fallback
behavior. Compare optimized output with tier 0 and the pinned CPython oracle;
measure compilation overhead separately from steady-state throughput.
