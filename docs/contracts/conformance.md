# Pon conformance and test-evidence contract

This contract describes the current differential and regression gates. It
records evidence boundaries rather than claiming complete CPython
compatibility. See [ADR 0004](../adr/0004-ratcheted-differential-conformance.md)
for the ratcheted-floor decision.

## Differential environment and floors

The vendored corpus, test sources, and committed floor tags are pinned to
CPython `v3.14.0` (`pon-conformance/vendor/cpython-3.14/REVISION`). Corpus
modules invoke the executable named `python3.14` with `TZ=UTC` and
`PYTHONHASHSEED=0`. Before CPython-backed comparisons, the runner queries
`sys.version_info[:3]` from `python3.14` and requires exactly `3.14.0`; a
different patch version fails with an expected/actual diagnostic rather than
being reported under the vendored tag. If the executable is absent, suites
retain their existing unsupported or built-in-golden behavior. A passing
differential module means byte-identical observable output for the validated
executable and selected execution mode.

For strict evidence against the declared `v3.14.0` pin, provision CPython
3.14.0 at the runner's `python3.14` path (including in CI and environments
used to update floors). A local CPython 3.14 patch release remains useful for
exploratory same-minor testing, but the pinned gates reject it rather than
labeling it as 3.14.0 evidence. If the project chooses to support any 3.14
patch release as an oracle, change the runner/report schema to record both the
vendored source revision and actual runtime version, and define how floors are
keyed before accepting such results. Never relabel a patch-release result by
changing only the floor tag.

The `cpython-full` oracle uses the selected installed CPython executable with
the vendored CPython test and standard-library sources. Before those vendored
sources are imported on the CPython side, the generated driver primes the
installed interpreter's `sysconfig.get_config_vars()`, then restores the
vendored library path and loads the vendored `sysconfig` implementation. This
preserves the oracle binary's actual build-time capability values (including
`HAVE_*`) while keeping test inputs and library source controlled by the
repository. Pon's side uses Pon's own `sysconfigdata`; the oracle priming step
does not grant Pon capabilities. See the [native OS/POSIX implementation
map](../designs/native-os-posix.md#oracle-metadata-and-vendored-tests) for the
flow and its limitations.

Priming `sysconfig` fixes build-capability metadata selection; the shared
runner preflight independently validates the exact interpreter version before
any CPython-backed gate begins.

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

For `cpython-full`, per-test `ok`, `FAIL`, `ERROR`, and `skip` outcomes are
distinct. In particular, `oracle=ok` versus `pon=skip` is a coverage difference,
not a passed differential test, even though `unittest` itself counts a skip as
non-failing. A killed process or malformed outcome block is also not a valid
zero-mismatch result. The suite's fail/unsupported scoreboard records do not
by themselves make the command exit nonzero; use and inspect the scoreboard,
and use `--check-floor` for the committed ratchet. An exit code of zero alone
does not establish that the per-test vectors matched.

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
6. When a full-suite result depends on platform capability guards, record the
   actual CPython executable/build used. Keep its build metadata distinct from
   the vendored test source and from Pon's runtime metadata.

The main implementation is in `pon-conformance/src/`; gate orchestration is in
`scripts/gate.sh`. The committed floors and divergence ledger are the evidence
artifacts, not generated summaries in documentation.