# Pon conformance and test-evidence contract

This contract describes the current differential and regression gates. It
records evidence boundaries rather than claiming complete CPython
compatibility. See [ADR 0004](../adr/0004-ratcheted-differential-conformance.md)
for the ratcheted-floor decision.

## Differential environment and floors

Corpus modules are compared against CPython 3.14.0 with `TZ=UTC` and
`PYTHONHASHSEED=0`. A passing differential module must produce byte-identical
observable output under the selected execution mode.

| Evidence | Current source of truth | Meaning |
| --- | --- | --- |
| JIT corpus floor | `conformance-floor.json` | Previously passing modules must continue to pass. |
| AoT parity floor | `aot-parity-floor.json` | The separate AoT passing set must not regress. |
| CPython full-suite floor | `conformance-full-floor.json` | Ratchets the subset of CPython's own test suite currently admitted. |
| Known oracle divergences | `pon-conformance/divergence-ledger.toml` | Documents cases that must not be hidden by silently changing expected results. |

The README currently reports 244 JIT-floor modules and 233 AoT-floor modules;
the JSON files are authoritative if these counts change.

## Standing gate

`scripts/gate.sh fast` runs the workspace build and tests, JIT floor, AoT
floor, and `ft-stress`. `scripts/gate.sh full` adds the CPython full-suite
check, benchmarks, tier-0-only differential run, seeded fuzzing, and the
package-manager end-to-end fixture test. Only the actual gate output supports
a claim that a gate passed.

The suites are independent meters:

- `cpython` tests the selected corpus through the JIT path.
- `aot-parity` tests the selected corpus as compiled native executables.
- `cpython-full` exercises the admitted portion of CPython's own test suite.
- `fuzz` searches differential cases and must be reviewed by seed and count.
- `ft-stress` exercises selected no-GIL and GC/thread paths.
- `bench` measures performance; it does not establish semantic correctness.

## Change rules

1. Add a focused regression case for a newly fixed behavior and run it against
   the pinned CPython oracle.
2. Keep corpus test inputs immutable after landing; add new coverage rather
   than editing an existing case to make a regression disappear.
3. Advance a floor only with verified evidence and explain any intentional
   baseline change. A larger aggregate count does not excuse a regression in a
   previously passing module.
4. Run both JIT and AoT checks when a change can affect shared IR, runtime
   helpers, or linking; run `ft-stress` for threading/GC changes.
5. Do not infer native-extension, package, platform, or complete standard
   library compatibility from these corpus floors.

The main implementation is in `pon-conformance/src/`; gate orchestration is in
`scripts/gate.sh`. The committed floors and divergence ledger are the evidence
artifacts, not generated summaries in documentation.