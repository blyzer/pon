# Pon JIT tier-up and OSR contract

This contract records the current runtime tiering policy and the boundary
between `pon-runtime` and `pon-jit`. It applies to in-process JIT execution;
AoT builds do not run the tier-up driver. Sources:
`pon-runtime/src/abi.rs`, `pon-runtime/src/object.rs`,
`pon-jit/src/tierup.rs`, and `pon-codegen/src/baseline/control.rs`.

## Tiers and triggers

- Tier 1 is off by default until it has seen more use. The tier-up hook is installed only if `PON_OPTIMIZE` is set to something
  other than `0`. The rest of this contract applies when it is.
- Tier 0 is the broad-coverage compiled path. Tier 1 is the same lowering with
  inline paths for small ints: each one tests its operands and calls tier 0's
  helper if they do not fit. Values have the same forms in both tiers, so
  nothing is ever transferred back to tier 0.
- The runtime increments a saturating function-entry counter and probes tier-up
  at 16 calls. It increments a loop-backedge counter and probes at 10,000
  backedges. These are current implementation constants, not tuning guarantees
  or warm-up latency promises.
- The function state is `tier0`, `queued`, `tier1`, `deferred`, or `disabled`.
  A compare-and-swap permits one queued request at a time. `PON_TIER0_ONLY`
  disables the runtime tier-up hook. A non-empty `PON_SYNC_TIERUP` selects
  synchronous compilation; otherwise each `TierUpDriver` uses one background
  compiler thread.
- Compiled code does not deoptimize at present. The runtime keeps the
  accounting (`pon_deopt_note`): after repeated tier-1 deoptimization, 64 fast-to-cold transfers in an epoch
  reset dispatch to tier 0 and defer another attempt. The retry thresholds are
  multiplied by `2^min(epoch, 6)`; after the configured epoch limit (8), the
  function is disabled from further tier-up. These constants describe current
  code, not a promise that tier 1 always wins.

## Compilation, publication, and fallback

The runtime owns counters, function state, and the dispatch cell; `pon-jit`
owns compilation and executable-code lifetime. A queued request snapshots
feedback, pins the function so GC cannot collect it, and identifies the
registered IR. The compiler builds tier-1 code from the registered module off
the executing path by default. The finalized code owner is retained for the driver's lifetime.

Installation succeeds only if the function is still queued. The tier-1 entry
and optional OSR entry are published through their atomic dispatch fields. If
the function is no longer queued, the request is abandoned. If compilation
fails, or the function has nothing that tier 1 lowers differently
(`can_optimize`), the function remains on its tier-0 entry and tier-up is disabled for that
function. Compilation failure is not a Python program failure.

An inline path must give exactly what the helper would, including the class of
the result, or call the helper. Feedback must not decide Python semantics.

## OSR entry

OSR is requested from a loop backedge and is keyed to the IR loop-header block.
An OSR entry is installed only for a matching loop-header request whose live
transfer set fits the current 16-slot limit. The `repr(C)` transfer buffer
contains the header and live count followed by boxed values: locals in
ascending local order (`NULL` for unbound locals), then live IR values in
ascending value order. The baseline tier constructs the buffer and calls the
matching entry; if no matching entry is published, it continues through the
baseline loop path. A function over the live-slot limit may still tier up for
future function entries without OSR at that loop.

OSR must preserve the baseline loop's live values, exception behavior, and
return/error conventions. Changing buffer layout, live-value ordering,
eligibility, or deoptimization state is a runtime ABI change and requires
coordinated runtime/JIT/codegen updates.

## Validation boundary

- `pon-jit/src/tierup.rs` tests cover loop-backedge OSR
  publication, failed-tier-up behavior, and deoptimization backoff.
- `pon-codegen/src/baseline/small_int.rs` holds the inline paths. `run_cli`
  runs the same programs with and without tier 1.
- `pon-codegen/src/baseline/control.rs` owns OSR live-state transfer emission;
  runtime callbacks and the tier-up state live in `pon-runtime/src/abi.rs` and
  `pon-runtime/src/object.rs`.
- Tiering changes require focused JIT tests plus JIT-versus-tier-0 differential
  coverage. Changes affecting shared semantics or generated helper/linking
  behavior also require applicable AoT parity. GC roots/pinning changes require
  the relevant GC/thread stress checks.
- Existing support for background compilation, OSR, and feedback is not a
  benchmark claim or a guarantee that every function can be optimized.

See [ADR 0006](../adr/0006-feedback-driven-tiering-and-osr.md) for the durable
architecture choice and [the lifecycle design](../designs/jit-tiering-osr.md)
for the source-oriented flow.
