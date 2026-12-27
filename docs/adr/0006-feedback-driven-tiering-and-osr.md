# 0006 — Keep tier-up runtime-owned and optimization JIT-owned

- Status: Accepted (retrospective record of the implemented architecture)
- Date: 2026-12-19

## Context

Pon's runtime contains function and loop hotness probes, feedback cells, and a
function dispatch state. The JIT registers a backend hook, compiles hot
functions, and can install an OSR entry for a hot loop. The shared baseline
path remains the execution fallback. The implementation establishes this
boundary; the available history does not preserve a complete written
comparison of the original alternatives.

## Decision

1. Keep hotness, per-function tier state, and dispatch publication in the
   runtime; keep Cranelift tier-1 compilation and executable-code ownership in
   `pon-jit`, connected by opaque hooks rather than a runtime dependency on the
   JIT implementation.
2. Treat feedback as optimization input only. Tier-1 assumptions require
   generated guards and a correct baseline/cold fallback.
3. Support function-entry tier-up and loop-header OSR as separate entry paths.
   OSR transfers explicit live state; it is optional when the target or live
   set is not eligible.
4. Keep tier-0 usable when the hook is disabled, compilation is deferred or
   fails, OSR is unavailable, or deoptimization backs a function down.
5. Keep exact thresholds, state transitions, OSR layout, and deoptimization
   backoff in the [JIT-tiering contract](../contracts/jit-tiering.md), not as
   duplicated numbers in this architectural decision.

## Consequences

- Runtime helpers, generated code, GC rooting, tier-up queue ownership, and
  code lifetime must be reviewed together when changing the boundary.
- JIT performance claims require a recorded baseline and must separate compile
  cost from steady-state results; feature presence is not evidence of speedup.
- Changes affecting shared semantics require differential JIT and AoT
  evidence; tier-up-specific changes also require tier-0 comparison and OSR
  transfer coverage.
- This ADR records the implemented direction, not a guarantee that every
  function reaches tier 1 or that every function is OSR-eligible.

## Evidence and implementation map

- `pon-runtime/src/abi.rs` owns tier-up probes, hook calls, OSR lookup, and
  deoptimization/backoff accounting; `pon-runtime/src/object.rs` owns function
  dispatch state and tier-1/OSR fields.
- `pon-jit/src/tierup.rs` owns the compile queue, background worker, feedback
  snapshot, installation, OSR compiler entry, and tier-up tests.
- `pon-codegen/src/baseline/control.rs` emits loop polls and OSR state
  transfers; `pon-codegen/src/baseline/small_int.rs` holds its inline paths.
- The [JIT-tiering contract](../contracts/jit-tiering.md) records current
  invariants; the [tier-up/OSR design](../designs/jit-tiering-osr.md) maps the
  lifecycle and code seams.
- [ADR 0002](0002-shared-ir-native-execution.md) records the broader shared-IR
  JIT/AoT architecture.
