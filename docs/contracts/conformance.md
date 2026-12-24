# Pon conformance and test-evidence contract

This contract describes the current differential and regression gates. It
records evidence boundaries rather than claiming complete CPython
compatibility. See [ADR 0004](../adr/0004-ratcheted-differential-conformance.md)
for the ratcheted-floor decision.

## Differential environment and floors

The vendored corpus, test sources, and source tag in committed floors are pinned
to CPython `v3.14.0` (`pon-conformance/vendor/cpython-3.14/REVISION`). The
approved runtime policy accepts stable CPython 3.14 patch releases (`3.14.x`),
including the locally installed 3.14.8, but rejects other minor lines and
pre-releases. Corpus modules invoke `python3.14` with `TZ=UTC` and
`PYTHONHASHSEED=0`. The runner records the actual stable executable version as
`cpython_version`; `cpython_tag` continues to mean only the vendored source
revision. If the executable is absent, suites retain their existing
unsupported or built-in-golden behavior.

Each committed floor records both `cpython_tag` (vendored source revision) and
`cpython_runtime_line` (`3.14`). Floor checks require a report to include an
matching source tag and an actual runtime version on that line; floor updates
derive the line from the validated executable and fail if its version is
missing. This allows patch releases without relabeling results or allowing a
different vendored source tag or CPython minor line to silently consume the
same baseline. Since test sources stay at `v3.14.0`,
the oracle's build metadata and patch behavior remain part of the recorded
evidence; changes in a later 3.14 patch may still reveal differences that
require investigation rather than automatic floor changes.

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
runner preflight independently validates that the interpreter is a stable
CPython 3.14.x release before any CPython-backed gate begins.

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
non-failing. One narrowly scoped exception is
`test.test_marshal.CodeTestCase.test_same_filename_used`: CPython marks it as an
implementation detail specific to CPython, and Pon records that exact reason as
`skip-cpython-only`. When CPython also skipped a test, the comparator treats
that marker as an equivalent skip outcome; it does not treat it as equivalent
to a CPython pass, except for that exact pinned test/reason pair. Pon's
supported function-code-shell marshal contract is independently exercised by
`marshal_function_code_shell.py` in the shared corpus. The skipped test checks
CPython's `co_filename` object identity across a parent and nested code object
after marshal round-tripping; Pon's code-shell representation does not claim
CPython bytecode or code-object graph identity. Other skips remain differential
mismatches. A killed process or malformed outcome block is also not a valid
zero-mismatch result. The suite's fail/unsupported scoreboard
records do not by themselves make the command exit nonzero; use and inspect the
scoreboard, and use `--check-floor` for the committed ratchet. An exit code of
zero alone does not establish that the per-test vectors matched.

In the current `test_marshal` run, Pon reports 15 skips and the CPython 3.14.8
oracle reports 14. Six C-API tests skip on Pon because they are CPython-specific;
the oracle skips the same six because this interpreter was built without
`_testcapi`. Both sides also skip one `_testinternalcapi` test and seven
large-value tests whose memory requirements exceed the host's available
resources. The one additional Pon skip is `test_same_filename_used`, explained
above; these counts and memory thresholds can differ by interpreter build and
machine.

## Change rules

1. Add a focused regression case for a newly fixed behavior and run it against
   the selected stable CPython 3.14.x oracle; retain its exact version in the
   report.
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