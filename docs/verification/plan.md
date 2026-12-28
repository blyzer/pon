# Verification plan

Which checks Pon should keep, add or reject, what they cost, and the work that
follows. This is a proposal: nothing here is implemented unless it says so. The
decisions are drafted as [ADR 0007](../adr/0007-layered-verification.md) and
[ADR 0008](../adr/0008-collector-and-memory-safety-verification.md).
Compatibility, differential testing, execution modes, native interoperability
and the OMP2 boundary are in [compatibility.md](compatibility.md).

Labels: **M** measured, **S** read in source, **E** estimated or judged.
Measurements are for commit `f567611` on Linux x86-64 with 4 cores, unless
another commit is named. The machine was shared, so CPU seconds count and wall
time does not. "Combined build" is commit `41e4336`, pull requests 43 and 44
together, which are open. Patches and scripts are in
[`evidence/`](evidence/).

## 1. Result

**Pon needs better use of the tools it has, not a larger set of tools.** The
smallest sufficient set, by concern, is the first table of the [overview](README.md).

It needs no new production dependency and no new package in `Cargo.lock`. The new
developer tools are AddressSanitizer, which comes with the pinned nightly
compiler, and an advisory checker for dependencies. Both run in a weekly job only.

The work starts with defects, not with tools. The study found memory errors in
plain Python programs that CI passes (section 11, P0).

## 2. Decision matrix

Benefit and cost are scores from 0 to 5 and are judgement (E). Days are
estimates for a person who knows Pon. T0 to T4 are the tiers of section 9.

### The twelve layers

| Layer | Existing | Candidates | Selected | Benefit | Cost | Days | Worth it? | Placement | Decision |
|---|---|---|---|---:|---:|---:|---|---|---|
| L0 static analysis | rustc; Clippy rules in `Cargo.toml` that no gate runs; tag check `pon-runtime/tests/tag_discipline.rs` | Clippy, cargo-deny, cargo-audit, cargo-geiger, CodeQL, Semgrep, Ruff, Pyright | Warning count of `pon-gc` and `pon-runtime` may not rise; small Clippy deny list; advisory check | 3 | 1 | 1 | Yes | T1; advisories T3 | Adopt |
| L1 unit, conformance | `cargo test` (723 tests), corpus and floors | cargo-nextest, rstest, pytest | Existing tools; list the unlisted programs; five gap tests | 5 | 1 | 2 | Yes | T1 | Optimize |
| L2 property | proptest in `pon-gc` and `pon-runtime`; Hypothesis in CI | QuickCheck, Bolero | proptest and Hypothesis, with new properties | 5 | 1 | 2 | Yes | T1, longer in T2 | Retain, extend |
| L3 stateful | Step vectors for dict and set, rounds for the collector | proptest-state-machine, Hypothesis stateful, Bolero | The same step vectors; graphs with finalizers and weak references | 4 | 1 | 1 | Yes | T1 | Adopt with existing tools |
| L4 fuzzing | Template fuzzer `pon-conformance/src/fuzz.rs` | cargo-fuzz, Bolero, AFL.rs, AFL++, libFuzzer, Atheris | None as a job | 1 | 3 | 0 | No | By hand | Reject; remove the template fuzzer |
| L5 concurrency | `ft-stress`, threaded CLI tests, two Loom tests of copied code | Loom, Shuttle, ThreadSanitizer, Stateright | Plain threaded tests on real code; Loom on real code as a trial | 4 | 1 (Loom 2) | 1 (+2) | Yes | T1 | Adopt; trial for Loom |
| L6 symbolic, model checking | None | Kani, CrossHair, Stateright, TLA+, Quint | None | 1 | 3 | 3 | Not now | - | Defer Kani; reject the rest |
| L7 solvers | None | Z3, cvc5, Bitwuzla, Varisat | Z3 by hand for a single lemma | 1 | 2 | 0 | No | - | Reject as a standing tool |
| L8 formal proof | None | Verus, gdp-wired, Creusot, Prusti, Aeneas, hax, Lean 4, Rocq | None | 0-1 | 5 | - | No | - | Reject |
| L9 mutation | None | cargo-mutants, mutmut, Cosmic Ray | cargo-mutants on `pon-gc`, by hand | 2 | 2 | 0.5 | Rarely | T4 | Defer |
| L10 differential | Corpus, CPython suite, AoT parity, Hypothesis | Forced collection, optimizer runs, metamorphic checks | Corpus with GC stress 100 and poison; new random programs | 5 | 1 | 1 | Yes | T1, T2 | Adopt |
| L11 fault injection | `PON_GC_STRESS`, size-limit tests, tier-up failure test in `pon-jit/src/tierup.rs` | failpoints, allocation failure, process failure | Existing tests, extended when a defect asks for it | 2 | 3 | - | Not now | - | Defer |

### Supporting disciplines

| Discipline | Existing | Candidates | Selected | Benefit | Cost | Days | Worth it? | Placement | Decision |
|---|---|---|---|---:|---:|---:|---|---|---|
| Dynamic memory safety | `PON_GC_POISON` | ASan, Valgrind, Miri, TSan, LSan, MSan, UBSan | ASan with slot poisoning on the CLI tests; Valgrind by hand | 4 | 2 | 2 | Yes | T3 | Adopt |
| Miri | None | Miri on `pon-gc` | One-word pointer fix; the weekly run waits | 1 | 1 | 0.5 | Fix only | T3 if started | Fix; defer the job |
| Collector | proptest, `scripts/gc-stress/run.sh` (54 cases, not in CI) | Kani, Verus, TLA+ | `gc-stress` in CI with new cases | 5 | 1 | 1 | Yes | T1 | Adopt |
| Compiler, JIT, AoT | JIT and AoT floors | Threshold switch, SMT validation | Keep both floors; threshold switch and Hypothesis when the optimizer becomes the default | 3 | 2 | 1 | Partly | T2 | Partition |
| Native interoperability | 26 C API tests | Layout probe, real packages | Existing tests; type check in `member_descr_get` | 3 | 2 | 1 | Yes | T1 | Retain |
| Performance | `--bench` in `pon-conformance` | Criterion, Divan, pyperf, pyperformance | Extended bench against the previous `main` | 3 | 2 | 2 | Yes | T2, T4 | Optimize |
| Resource use | RSS-growth tests in `pon/tests/run_cli.rs` (Linux) | dhat, Massif | Existing tests; add one for each new leak | not scored | | | Yes | T1 | Retain |
| Platforms | Linux x86-64; two tests on macOS arm64 | More runners | Full run on both systems and both processors before a release | not scored | | | Yes | T4 | Optimize |
| OMP2 | None | Skill integration | No change to Pon ([compatibility.md](compatibility.md), section 8) | - | - | 0 | No | - | Not applicable |

## 3. Cost and benefit

"Found" lists real defects on clean code. Planted defects (D01 to D12, see
[`catalog.md`](evidence/defects/catalog.md)) were chosen by hand, so they
compare tools but give **no detection rate**. Lines, packages and memory are in
[experiments.md](experiments.md), section 4.

| Check | Real defects found | Planted defects it adds | CPU s per run | Upkeep (E) |
| --- | --- | --- | --- | --- |
| 17 + 5 unlisted corpus programs | 5 language defects | - | not timed alone | Low |
| Corpus, GC stress 100, poison | Freed `__module__` strings | - | 130 (release) | Low |
| New properties and exhaustive tests | None new; they reproduce the weak-reference defect | D03, D06; D07 and D10 faster than elsewhere | about 7 | Low |
| Plain threaded tests | Inline cache mixes two types | D04 | 5 | Low |
| `gc-stress`, two new cases | - | D08 | 36 release, 85 debug at period 100 | Low |
| Hypothesis | None in a new 5-minute run; it led to earlier fixes | D10, D07; D05 only with other seeds than CI's | 224 | Low |
| Five `pon-gc` tests | None; they close 25 test gaps | - | under 1 | Low |
| ASan with slot poisoning | Old dict or set held by a young dead object | D08 with a trigger program | about 1,950 with build | Medium |
| Valgrind | The same defect | misses D08 | 3,227 | Low, but slow |
| Loom on real code | Missed signal, possible on arm64 only by the memory model | D04 | about 1 | Medium |
| Kani | None | D12, which a five-line script also shows | 4-194 a harness | High |
| cargo-fuzz | 3 minor: nesting abort, two in `marshal.dumps` | none alone | 902-980 build, then open-ended | High |
| cargo-mutants, `pon-gc` | None | - | 1,495 | Reading 92 survivors |
| Z3 script | None | - | under 1 | Not tied to the code |
| proptest-state-machine | None | none | same as step vectors | Medium |
| Shuttle | None | none alone | under 1 | Medium |
| Template fuzzer | None in 2,700 programs | none | 6 | Cannot fail |

Reading of the table:

- **The best checks were already in the repository** and were not run, or did
  not include the program that shows the defect.
- History agrees. Of 51 defects in the git history up to `2446f6f`, 12 fall
  to fault injection (mostly forced collection) as best detector, 8 to
  differential testing, 6 to stateful tests, 5 to properties; none has a model checker, solver or proof tool as its first choice
  (E: the assignment was made with hindsight).
- No tool with an annotation or a second compiler found a defect that a plain
  test could not find.
- What costs most is developer time spent on reports. That is why tools with
  many survivors or false alarms score worse than their run time suggests.

## 4. Property-testing tools

| | proptest | QuickCheck | Bolero | Hypothesis |
|---|---|---|---|---|
| In Pon | Yes, `Cargo.toml`, 1.12 | No | No | CI only, 6.179.0 |
| Tried here | Yes | No | No | Yes |
| Generators | Strategies that combine, weights, dependent values | One per type | By type, plus combinators | Strongest for Python values and programs |
| Shrinking | Good for steps (D05: 4-8 steps). Poor where `prop_map` builds a block (D02: up to 115 nodes) (M) | Weaker, by its own README | On every engine, by its documentation | 1-3 operations for sets (M). `test_integers` always prints 35 fixed operations |
| Failing case kept | `proptest-regressions/`; lost when the process aborts (M) | No file | Saved inputs replayed by `cargo test`, by its documentation | Local database, printed example |
| Same input again | `PROPTEST_RNG_SEED` | Seed | Input file | Fixed when `CI` is set |
| Coverage guidance | No | No | Through fuzzers | No |
| Cost | 0.03 CPU s to find D01, D02, D05 or D09 | - | not measured | 11 programs per CPU s |
| Cross-language | No | No | No | Yes: runs in CPython, drives Pon as a process |
| Verdict | **Primary for Rust** | Reject: nothing it adds | Reject | **Primary for Python** |

Gaps in the present properties, not in the tool: no finalizers or byte counters
(D03), no user `__eq__` (D06), no `&=` (D07), no int against float (D10).
20,000 cases did not help. The new properties for finalizers, for keys with an
`__eq__` that changes the dict, and for int against float find D03, D06 and D10
in at most 38 cases with each of five seeds (M).

Rules for new tests:

1. If all small cases can be listed in a few seconds, list them. Removal from a
   set with up to three elements is 1.1 million cases in about 1 s.
2. Otherwise a proptest step vector against a simple Rust model.
3. Whole programs go to Hypothesis against CPython. Python's rules, not
   mathematical identities, are the reference: NaN, `-0.0`, `bool` as `int`, and
   user `__eq__` break them.

Generators exist for ints at their limits, dict and set steps, slices, object
graphs and `marshal` values (`pon-runtime/src/properties.rs`,
`pon-gc/src/properties.rs`, `pon-runtime/src/native/marshal.rs`), and in
Hypothesis for strings, floats, complex, formatting, classes and operators. To
add: finalizers, weak references, keys with side effects, sets inside `marshal`
values, nested exceptions.

## 5. Bolero, proptest and cargo-fuzz

Bolero was assessed from its documentation and source; it was not built with
Pon. The cargo-fuzz and proptest figures are measured.

| Criterion | A: proptest + cargo-fuzz | B: Bolero everywhere | C: proptest + some Bolero | D: cargo-fuzz + own generators | E: what Pon has, extended |
|---|---|---|---|---|---|
| Duplicate harnesses | Some; steps can be shared | Least | Two styles | Some | None |
| Migration | 2 targets, 128 lines | Rewrite three proptest modules | A few targets and a new command | Loses structured shrinking | None |
| Generators | Strong | Good, less documented | Both | Written by hand | Strong |
| Shrinking | Structured; bytes in the fuzzer (2,967 to 1,275 bytes) | Structured, by its documentation | Both | Bytes | Structured |
| Reproduction | Seed and file; crash file | Input files | Both | Crash file | Seed and file |
| Speed | `marshal` 5,715, lowering 1,064-1,123 inputs per second with ASan | not measured | not measured | as A | 20,000 graph cases in 9 CPU s |
| Model checking | No | Kani for small harnesses | Kani | No | No |
| Toolchain | Nightly (present), C++ compiler | the same, plus two Linux packages | as B | as A | None |
| CI | One job, about 900 CPU s to build | One job and a migration | Two tools | One job | Seconds |

**Decision: E.** Coverage guidance had its chance on the two best targets, and
the result does not pay for a job:

| Target | Result (M) |
|---|---|
| `marshal.loads` | 3.4 million inputs, no crash. The proptest finds the planted defect D09 in 0.01-0.06 CPU s, the fuzzer in 0.09-1.43 |
| `marshal` round trip | Two real defects. A proptest with sets would reach them |
| Source text to IR | One real defect, the nesting abort, after 317 s; none in 675,352 more inputs |

- **Bolero would unify what Pon does not want twice.** Its one unique gain is one
  harness for a property test and Kani, and Kani is deferred. A shared layer
  would also tie all tests to one project's release rhythm.
- **cargo-fuzz is better than Bolero** when the input is raw bytes, Pon owns the
  decoder, and speed matters more than structure. Use it by hand after a larger
  change to `marshal.rs`, or after an upgrade of `ruff_python_parser`. The
  lexer and parser are not Pon's code.
- Do not fuzz the execution of Python programs in one process: runtime state,
  aborts and endless loops need separate processes, which Hypothesis' worker has.
  A decoder for bytecode does not exist.

## 6. Collector strategy

**What exists (S).** A stop-the-world mark and sweep collector that never moves
objects, with 64 KiB spans for objects up to 1 KiB (`pon-gc/src/lib.rs`,
`Heap::collect`, `HeapState::sweep`). No reference count, no generations, no
incremental marking. A "young" flag only protects a new object from the first
collection it lives through. Concurrent marking has code but no production caller. Roots come from a
hand-written list (`collect_impl`, `pon-runtime/src/abi.rs`), thread states and
stacks (`pon-runtime/src/stackmap.rs`). Finalizers run after the sweep, with user
code first; the memory is freed in a later cycle.

**Defects found in this study (M).**

| Defect | On `f567611` | On the combined build |
|---|---|---|
| A dict or set that is old, held only by a young dead object, is finalized; the next cycle follows the pointer to its freed table. Ten lines of Python, no `gc` call | SIGSEGV in 15 of 15 | 0 of 15. Not yet run under ASan |
| A weak reference used in `__del__` returns an object that is then finalized while in use | Wrong in 5 of 5 | Right in 5 of 5 |
| `__module__` of `io.StringIO`, `pickle.PickleBuffer`, `_curses.window` is freed, because their namespace is never reported | Wrong in 3 of 3 | Still present for the first two |

All three are in the connection between runtime and collector, not in marking or
sweeping. So a proof of the mark and sweep algorithm would have found none.

| Property | How to check it | Level |
|---|---|---|
| Reachable objects stay intact; old unreachable ones go, cycles included | proptest `collections_keep_exactly_what_is_reachable` (exists) | Real `pon-gc` code |
| Finalizers run once, see intact objects, may allocate, keep themselves or a neighbour | New proptest `finalizers_see_and_keep_intact_objects` | Real `pon-gc` code |
| No code sees a finalized object through a weak reference | New proptest `instances_from_weak_references_are_intact` | Real runtime |
| Finalizers leave an object that can still be traced | `gc-stress` case with an old dict and set in a young holder; ASan | Real runtime |
| The root list is complete | `gc-stress` cases and corpus under stress. Only a program that uses the root can show it | Real runtime |
| Collection is triggered again | Existing unit tests; byte count after each round in the new proptest (D03) | Real code |
| Slots are zeroed, bitmaps agree | `exhaustive_alloc_small`; the five gap tests | Real code |
| Stopping and resuming threads | Plain two-thread test (finds D04 in 5 of 5); Loom as a trial | Real `handshake.rs`; the loop in `sync.rs` is a copy |
| Order of finalizers | Only "user code before plain ones". No further order is promised | - |

**Reference model.** The list of nodes, edges, roots, age and finalized flags in
the property tests is the executable model. A second one in TLA+ or Quint is
not needed: Loom can check the only real protocol on the shipped type.

| Method | Verdict for the collector |
|---|---|
| Object graphs, with several rounds | Adopt |
| Forced collection with poison | Adopt. Poison covers small freed slots only, not large objects or tables |
| ASan | Adopt weekly; it sees freed tables |
| Kani | Defer: `sweep` over 70 slots takes 41 CPU s; the harness for large objects did not finish |
| Verus, gdp-wired | Reject: raw pointers and callbacks are outside what they handle well |

**Rule for finalizers.** A finalizer must leave empty vectors and null pointers
behind, because a later cycle may trace the block. The combined build does this
for dict, set, frozenset and exception slots. It removes the crash but not every
cause: the collector there still keeps a young unreached object without tracing
it, unless the object has user code to run (S). The rule is therefore needed.

## 7. Memory-safety strategy

| Tool | Rust runtime | Object slots | JIT code | C libraries | Platforms | Result here | Decision |
|---|---|---|---|---|---|---|---|
| GC stress and poison | Indirectly | Yes, small freed slots | Yes | No | All | Found the freed `__module__` strings | **T1** |
| AddressSanitizer | Yes | Only with the slot patch | Its loads are not checked | Only if rebuilt | Linux, macOS arm64; tried on Linux x86-64 | 3 CLI tests show a real use after free | **T3** |
| Valgrind | Yes | No | Yes | Yes | Linux; no Apple Silicon | The same 3 tests, no build or patch, 1.7 times the CPU time of a full ASan job | By hand |
| Miri | `pon-gc` only | Above 1 KiB only | Cannot run it | No | Any host | One formal finding, no effect today | Fix the finding; defer the job |
| ThreadSanitizer | Yes, with a rebuilt standard library | Races only | Misses races, may report false ones | Only if rebuilt | Linux, macOS arm64 | Not tried | Defer |
| UBSan | Not for Rust | - | - | C parts only | - | Not tried | Reject |
| LeakSanitizer | Yes | No | - | - | Linux; macOS x86-64 | Pon leaks type objects on purpose | Reject |
| MemorySanitizer | All code must be rebuilt | - | False reports | All | Linux | Not tried | Reject |
| GDB, LLDB | Diagnosis only | | | | Both | Used to confirm the cache defect | Keep, by hand |

**Conditions for ASan (M).** Without them it reports nonsense or frees live
objects:

| Condition | Why |
|---|---|
| `RUSTFLAGS` repeats `-Cforce-frame-pointers=yes` | `RUSTFLAGS` replaces the flags in `.cargo/config.toml`, and the stack scan needs frame pointers |
| `detect_stack_use_after_return=0` | Otherwise locals move to a stack the collector does not scan; 7 of 9 "keeps alive" tests fail |
| Stack scan reads through a function with `#[sanitize(address = "off")]` | Otherwise a false underflow stops the first script |
| Free slots are poisoned | Otherwise a missing root stays invisible |
| `detect_leaks=0`, `quarantine_size_mb=16`, `allocator_may_return_null=1` | Leaks are intended; memory-growth tests and one size test fail otherwise |
| Skip `deep_native_recursion_raises_recursion_error` | Frames are too large |

With all of these, the other 51 CLI tests passed on a build with a trial fix of the
use after free (M). The recorded cost run lacked the last two options and had 5
failures caused by the tool. The job keeps skipped tests in a list with one entry
today, and the list may not grow.

**Unsafe code boundary.** Most of the runtime is unsafe, so documenting every block
is not a plan. In `pon-runtime`, 54% of all function lines are in an `unsafe fn` (M).
The rule for changes is: a Rust value that holds an object across a call that
may collect uses `HeldRoots`, `Rooted` or a registered owner; a type with a
namespace calls `register_namespaced_type`; a finalizer leaves a traceable
object. `Span::new` should use `expose_provenance()` in place of `addr()`: one
word, and the machine code is identical (M).

**Not covered by any selected tool:** races in the runtime's data in general,
errors inside bundled C libraries, and wrong loads in generated code except by
Valgrind.

One crash of a second thread under Valgrind is unexplained
([experiments.md](experiments.md), section 3).

## 8. Compiler transformations

**Pon has few transformations of its own (S).** Python is parsed, lowered to
the IR (`pon-ir/src/lower.rs`), and lowered again by the baseline
(`pon-codegen/src/baseline.rs`). `desugar_module` returns its input unchanged.
Instruction selection and register allocation are Cranelift's (0.133.1).

| Transformation | Where | Checked by | Gap |
|---|---|---|---|
| Statements after `return`, `raise`, `break`, `continue` are skipped | `pon-ir/src/lower.rs` | Corpus | None known |
| `with`, `try`, comprehension and unpacking are rewritten to blocks and calls | `pon-ir/src/lower/with_.rs`, `try_.rs`, `comprehension.rs` | Corpus | **Three real defects**: `with a, b:`, the name after `except`, `:=` in a comprehension. Programs that no suite listed show them |
| Inline paths for small ints: `+ - * // % & \| ^ >>`, unary, comparison, truth | `pon-codegen/src/baseline/small_int.rs` | `inline_int_operators_agree_with_the_runtime` with limit values; corpus | Off by default; only 59 of 267 programs reach them |
| Removed boxes around truth tests (`branch_compare`, `number_values`) | same file | as above | as above |
| Entry into a running loop (OSR) | `pon-codegen/src/baseline/control.rs`, `pon-jit/src/tierup.rs` | CLI tests | as above |
| Constant folding, type or range specialization, transfer back to the baseline | **Do not exist** at this commit | - | - |

| Technique | Assessment |
|---|---|
| Comparison with CPython | **Primary.** All Pon modes share lowering and helpers, so only CPython can judge them |
| Baseline against optimizer | Useful once the optimizer matters. It needs low thresholds: with them Hypothesis found D11 in 3 of 4 runs, without them in 0 of 2 |
| Fixed table of limit values per operator | **Keep.** It found D11, and each new inline path must be added to it |
| Metamorphic checks | Only "with and without forced collection" and "same program in each mode" |
| Reference interpreter | Not applicable; there is none |
| SMT validation of each compiled function | **Not practical.** It needs a formal meaning for boxed objects, helper calls, exceptions and stack maps |
| SMT for one integer rule | Possible, but the table above finds the same errors and tests the real code |
| Alive2 and other LLVM tools | Do not apply to Cranelift |
| Kani | Checks the generator, not the code it generates |
| Cranelift's own checks | The IR verifier is on by default and Pon does not change that (`make_shared_flags`, `pon-codegen/src/isa.rs`). The register-allocation checker is off; its cost is not measured |

Cranelift advisories name the package `wasmtime`, so an automatic check of
`Cargo.lock` probably stays silent. Someone has to read Wasmtime's advisories.
Three of them affect the release that 0.133 belongs to, all for code sizes far
from normal Python (E: low risk).

## 9. Recommended stack and schedule

**Retain:** `cargo test`, proptest, corpus and floors, CPython suite, AoT parity,
Hypothesis, `gc-stress`. **Add:** complete corpus list, corpus under stress, new
tests, warning count, weekly ASan, bench against the previous version.
**Remove:** the template fuzzer and the `tier0diff` step of `gate.sh full`, which
repeats the floor because the optimizer is off anyway.
**Trial:** Loom on real code. All of it is development-only.

### Tiers

| Tier | When | Content | CPU cost | Limits |
|---|---|---|---|---|
| **T0** local | Before a commit | `cargo check`; tests of the touched crate | `pon-gc`: 1.5 s rebuild, under 1 s tests. `pon-runtime`: 29 s rebuild, 6-8 s tests (M) | 2 minutes after a first build |
| **T1** pull request | Every pull request and push to `main` | Today's gate and suite, plus the additions below | Today: fast gate 18 minutes, suite shards 54-65 minutes each (medians of runs before `f567611`, M) | Additions about 5 CPU minutes. New job limit: 45 minutes, 8 GB |
| **T2** nightly | Once a day if `main` changed | Hypothesis with new programs; corpus and `gc-stress` at period 10; bench. AoT parity stays in T1, where it runs today | Stress 10: 264 s for 267 programs, `gc-stress` 64 s (release, M). Two builds with the `ci` profile: about 1,123 s each (M for a release build with thin LTO). Hypothesis: 20 minutes (choice) | 90 minutes, 8 GB |
| **T3** weekly | Weekend, Linux | ASan job; advisories, with a manual look at Wasmtime's | about 1,950 s (M); advisory check not measured | 120 minutes, 8 GB |
| **T4** release | By hand before a release | All of the above on Linux and macOS, arm64 and x86-64; `cargo mutants -p pon-gc`; bench against the last release | cargo-mutants 1,495 s, 4.1 GB (M); the rest not measured on macOS or arm64 | None; the results are attached to the release |

### What T1 gains

| Addition | CPU s, release | CPU s, debug |
|---|---:|---:|
| Corpus, stress 100 and poison | 130 | not measured; about 240 (E, from 231 for the plain floor) |
| `gc-stress` at period 100 | 36 | 85 |
| New properties and exhaustive tests | - | about 7 |
| Plain threaded tests | - | 5 |
| Five `pon-gc` tests, 17 more programs | - | not timed alone |
| Template fuzzer removed | - | -6 |
| **Sum** | **about 180** | **about 330** |

The gate uses debug builds, so the sum is slightly above the target of 5
minutes. Measure it in the first pull request. If it stays above, move the
`gc-stress` script to T2 and keep the corpus under stress, which found a real
defect.

Not in T1: ASan, bench, cargo-mutants, Kani, fuzzing. Each costs more than it
would tell about a single change.

### Seeds, limits and artifacts

| Subject | Rule |
|---|---|
| proptest | T1 keeps `PROPTEST_RNG_SEED=42` (`scripts/gate.sh`), so a red gate belongs to the change. A plain `cargo test` uses new seeds |
| Hypothesis | T1 keeps `CI` set, so the programs are fixed. T2 runs without it, prints the seed, and sets `HYPOTHESIS_EXAMPLES` |
| Why both | With CI's programs D05 is missed; three random seeds all found it |
| A failure in T2 or T3 | Becomes a fixed test before the fix is merged. Commit `proptest-regressions/` files with the fix |
| Aborts | proptest loses the input. Repeat with the same seed, `PROPTEST_VERBOSE=2` and `--nocapture`. Turn on `fork` only by hand |
| Generated programs | One process each side, 20 s limit (`test_against_cpython.py`), no network |
| Memory | Each tool below 8 GB, so that it can run on a 16 GB machine. Two compile jobs for ASan (M: pon tests need 1.4 GB, linking not measured) |
| Artifacts of a failure | Program, seed, environment variables, commit, target, log. Keep 30 days (choice) |
| Bench JSON | Keep 90 days (choice) |
| Corpus files | Kept for ever; fixed after landing (`docs/contracts/conformance.md`) |
| Retries | None that turn red into green |
| macOS runner missing | Reported as "not run", not as passed. 60 of 75 failed runs in the sample had only this cause |

## 10. Performance regression

**Today (S).** `run_bench_gate` in `pon-conformance/src/main.rs` runs seven
kernels in a debug build and compares the baseline with the optimizer. It keeps
the best of five runs. It never compares with an earlier Pon, so it passes if
both become three times slower. CI does not run it. Its generated runner has its
own workspace, so it does not use the release profile of `Cargo.toml`.

**Baseline measurements (M, 11 rounds, medians, release build with thin LTO).**

| Subject | Pon | CPython 3.14.0 |
|---|---:|---:|
| Empty script | 6.0 ms, 17 MB | 13.2 ms, 14 MB |
| `import json, dataclasses` | 7.2-7.7 s | 0.034 s |
| Seven kernels, optimizer against baseline | 1.42 times faster | - |
| Eight ordinary programs, optimizer against baseline | 1.06 times faster | - |
| Eight ordinary programs without start-up | 13 to 36 times slower than CPython | - |

Import time is the largest cost for users, and no benchmark sees it. Two
likely causes were read in the source, not proven: Cranelift's verifier runs in
release builds (`make_shared_flags`), and `register_stack_map_index`
(`pon-runtime/src/stackmap.rs`) inserts into one sorted list.

**Strategy.**

1. Build the previous `main` and the new commit with the `ci` profile, in one job.
2. Run old, new and old again in rotated order, at least 11 rounds. The second
   old run measures the noise.
3. Compare medians and print the interquartile range. Compare output as well.
4. Workloads: the seven kernels, the eight ordinary programs, an empty script,
   `import json, dataclasses`, one AoT build and run, one loop that allocates
   with constant live data.
5. Record wall and CPU time, peak RSS, commit, compiler, processor and profile as
   JSON.

| Signal | Warn | Fail |
|---|---|---|
| Median time per program | above 10% | above 25%, or above 10% on two nights in a row |
| Peak RSS | above 10% | above 25% |
| Growth at constant live data | - | Existing limits in `run_cli.rs`, in T1 |
| Ratio to CPython | Report only | - |

The limits come from the measured noise: the medians of two runs of the same
binary differed by up to 7%. If old against old exceeds 10%, the run gives no
verdict. Noise on CI machines is not measured, so the first two weeks only
report. Pull requests get no time limit.

Not measured by any of this: GC pause times, compile time per function, code
size. Add a counter to `pon-runtime/src/gcstats.rs` when a change needs one.
Criterion, Divan, pyperf and pyperformance stay out for now (section 13).

## 11. Backlog

| Priority | Package | Kind | Days (E) | Needs |
|---|---|---|---:|---|
| **P0** | WP1 Merge pull request 44 | Runtime | own process | macOS runner |
| | WP2 Inline cache | Runtime, test | 1 | - |
| | WP3 Freed `__module__` strings, corpus under stress | Runtime, CI | 1 | WP1 for a green gate |
| | WP4 `with a, b:` | Compiler | 0.5 | - |
| | WP5 `RLock.acquire` | Runtime | 0.5 | - |
| **P1** | WP6 Complete corpus, four language defects | Test, compiler | 2 + 2 | WP4 |
| | WP7 Property and exhaustive tests | Test | 3 | WP1 for the weak-reference test |
| | WP8 `gc-stress` in CI, nightly job | CI | 2 | WP1, WP3 |
| | WP9 Five `pon-gc` tests, pointer fix | Test | 0.5 | - |
| | WP10 Warning count, Clippy list | CI | 1 | - |
| | WP11 Remove the template fuzzer | CI | 0.5 | - |
| | WP12 Small runtime fixes | Runtime | 3 | - |
| **P2** | WP13 Weekly ASan and advisories | CI, diagnostics | 2 | WP1 |
| | WP14 Loom trial | Test | 2 | WP2 |
| | WP15 Optimizer thresholds | Diagnostics, CI | 1 | Decision to turn the optimizer on |
| | WP16 Bench comparison | CI | 2 | WP8 for the nightly job |
| | WP17 Import time | Runtime | not estimated beyond 1 day of profiling | WP16 helps |
| **P3** | None: no formal verification is planned | - | - | - |
| **P4** | Register in section 13 | - | - | - |

**Start with WP1 to WP5.** They are memory errors, wrong attributes, and locks
that stay held. WP2, WP4 and WP5 do not depend on WP1.

## 12. Work packages

These hold for every package unless its block says otherwise: no new
development or production dependency, no fuzz target, no sanitizer setting, no
benchmark change. Rollback is a revert of the commit. A floor entry is added only
after the program passes against CPython 3.14.x. All packages leave the C API
layout unchanged.

### WP1 Merge pull request 44 (P0, ADR 0008)

| Field | Content |
|---|---|
| Kind | Runtime behaviour |
| Files | `pon-gc/src/lib.rs`; `pon-runtime/src/types/{dict,set_,frozenset,exc,weakref}.rs`; `pon-runtime/src/abi/map.rs`, `abi.rs`, `rooted.rs`, `native/{builtins_mod,io}.rs`; tests in `pon/tests/run_cli.rs` |
| Expected | Weak references to dead objects are cleared before any finalizer runs; finalizers leave empty tables |
| Accept | [`young_auto.py`](evidence/fuzz-asan/repro/young_auto.py), [`young_holder.py`](evidence/fuzz-asan/repro/young_holder.py), [`f1_dd.py`](evidence/defects/findings/f1_dd.py) right in 5 of 5; one macOS run; then one ASan or Valgrind run |
| Status | Done on the combined build except macOS and ASan |
| Risk | Large change to set and dict code. The Hypothesis and proptest runs cover it |

### WP2 Inline cache returns the attribute of another type (P0, ADR 0007)

| Field | Content |
|---|---|
| Kind | Runtime behaviour, test |
| Cause (S) | `FeedbackCell::ic_snapshot` uses the type's version as its sequence number, and every type starts at `VERSION_TAG_SEED` = 1. A reader can pair type A with the descriptor of type B |
| Files | `pon-runtime/src/object.rs` (`PyType::new`, `version`, `bump_version`); `pon-runtime/src/feedback.rs` (`ic_snapshot`, `ic_publish`, `record_attr`); `pon-runtime/src/descr.rs` (`generic_get_attr_cached`); `pon-runtime/src/capi/typeobj.rs` (`member_descr_get`) |
| Change | Versions that no two types share, taken from one counter; 0 stays "not cached". `PyType::new` is `const`, so the number must be assigned later, before the first record. Decide what happens when the 32-bit counter ends: stop caching, do not wrap. `member_descr_get` raises `TypeError` for an instance of another type |
| Tests | Threaded test in `feedback.rs` from [`plain.rs`](evidence/check/plain.rs); C API test with a foreign object; Loom model from [`loom_feedback.rs`](evidence/miri-loom/standalone/tests/loom_feedback.rs) with [`loom-switch-feedback.patch`](evidence/miri-loom/loom-switch-feedback.patch) (17 lines) |
| CI | The threaded test runs in `cargo test`. The Loom model joins it with WP14 |
| Docs | Comment on versions in `object.rs`; `docs/contracts/runtime-abi.md` if the meaning of the version is stated there |
| Accept | The test fails before and passes after, 5 of 5; [`c1.py`](evidence/miri-loom/c1.py) with 180 million lookups gives 0 wrong (before: 12); bench within 10% |
| Risk | `py_type_bump_version_is_monotonic` expects steps of one and must change. The fix itself was not built; models with different versions pass. The defect was seen again on the combined build |

### WP3 Freed `__module__` strings, corpus under stress (P0, ADR 0008)

| Field | Content |
|---|---|
| Kind | Runtime behaviour, CI |
| Cause (S) | The type is a leaked box with a namespace, but never calls `register_namespaced_type` (`pon-runtime/src/sync.rs`), so `collect_impl` does not see its strings |
| Files | `pon-runtime/src/native/pickle.rs` (`PICKLEBUFFER_TYPE`); `native/io.rs` (`STRING_IO_TYPE`, `BYTES_IO_TYPE`); `native/curses_.rs` (`WINDOW_TYPE`, `PANEL_TYPE`, `set_type_module`); `scripts/gate.sh` |
| Change | Register each type after it has its final address. Search for other types that set `tp_dict` without registering |
| Tests | [`stringio_module.py`](evidence/differential/repro/stringio_module.py), [`picklebuffer_module.py`](evidence/differential/repro/picklebuffer_module.py) and [`type_module_after_gc.py`](evidence/differential/repro/type_module_after_gc.py) as corpus programs |
| CI | New step: `PON_GC_STRESS=100 PON_GC_POISON=1` with `--suite cpython --check-floor` |
| Accept | `pickle_buffer` passes at periods 100 and 10; the step is green and its CPU time is recorded |
| Risk | The step may show more missing roots. That is its purpose |

### WP4 `with a, b:` does not leave `a` (P0, amendment to ADR 0004)

| Field | Content |
|---|---|
| Kind | Compiler |
| Cause (S) | `lower_with_stmt` (`pon-ir/src/lower/with_.rs`) enters all managers before it installs the handler |
| Change | Lower several items as nested statements, as the language reference defines them. Also for `async with` |
| Tests | [`with_exit_minimal.py`](evidence/differential/repro/with_exit_minimal.py), [`with_enter_fails.py`](evidence/differential/repro/with_enter_fails.py), then `lang_with_suppression_order.py` in `MANIFEST` |
| Accept | Equal to CPython in JIT and AoT; a lock is free after `with lock, open(missing)` fails |
| Risk | `break`, `continue` and `return` inside the body use the same exits; the corpus covers them |

### WP5 `RLock.acquire` ignores its arguments (P0, amendment to ADR 0004)

| Field | Content |
|---|---|
| Kind | Runtime behaviour |
| Files | `pon-runtime/src/native/thread.rs`: `rlock_acquire_entry`, `RLockState::acquire`; reuse `parse_acquire_mode` and the deadline of `LockState::acquire` |
| Expected | `acquire(False)` returns at once; a timeout ends the wait; `blocking=` and `timeout=` work as keywords |
| Tests | [`rlock.py`](evidence/defects/findings/rlock.py) as a CLI test with a time limit |
| Accept | Same results as CPython with a second thread holding the lock |
| Risk | The fairness reservation must be given back after a timeout |

### WP6 Complete corpus and four language defects (P1, amendment to ADR 0004)

| Field | Content |
|---|---|
| Kind | Test, compiler |
| Files | `pon-conformance/corpus/MANIFEST`; `pon-conformance/src/suite.rs` (`cpython_manifest_modules`); `conformance-floor.json`, `aot-parity-floor.json`, `conformance-full-floor.json` |
| Change 1 | Add the 17 passing programs ([`manifest-17.patch`](evidence/differential/manifest-17.patch)); fail if a file in `corpus/cpython/` is neither listed nor a named known failure |
| Change 2 | Protect the 45 suite modules that pass without protection, after a second equal run. Make the other harness changes of [compatibility.md](compatibility.md), section 4: keep skip reasons, match "unsupported" exactly, add `marshal_function_code_shell` to the floor, settle the reported version. Set `TZ` and `PYTHONHASHSEED` for AoT runs |
| Change 3 | Fix the name of `except ... as name`: in `pon-ir/src/lower/try_.rs`, `lower_handler_bodies` never clears it, and `clear_handler_name`, used for `except*` only, stores `None` instead of unbinding; `:=` in a comprehension (`lower/scope.rs`, `lower/control.rs`); unpacking that drains the iterator (`pon_unpack_seq`, `pon-runtime/src/abi/seq.rs`); `len(MagicMock())` (cause unknown) |
| Fixtures | `lang_exception_cleanup.py`, `lang_walrus_ternary_scope.py`, `lang_unpack_iterator_errors.py`, `mock_basics.py` and the programs in [`differential/repro/`](evidence/differential/repro/) |
| Docs | `docs/contracts/conformance.md`; module counts in `README.md` |
| Accept | All 263 files listed or named; a file added without an entry makes the suite fail; floors rise and never fall |
| Risk | A module that passes only sometimes. Hence the second run |

### WP7 Property and exhaustive tests (P1, ADR 0007)

| Field | Content |
|---|---|
| Kind | Test only |
| New files | From [`1-property-tests.patch`](evidence/property/harness/1-property-tests.patch): `pon-gc/src/properties/finalizers.rs`; `pon-runtime/src/properties/{instances,mixed_numbers,reentrant,sets}.rs`. The plain tests from [`harnesses.patch`](evidence/kani/harnesses.patch): `pon-gc/src/exhaustive.rs`, `pon-runtime/src/types/set_/exhaustive.rs`, `pon-runtime/src/abstract_op/boundaries.rs`, **without** the `kani_proofs.rs` files |
| Also change | `any_value` in `pon-runtime/src/native/marshal.rs`: add sets. `scripts/properties/test_against_cpython.py`: `__eq__` that changes its container, nested `raise`. One ordinary test for the growth of a set table, which the exhaustive tests do not reach |
| Models | List of pairs, list of elements, node graph, `num-bigint` |
| Leave out | The `pon-gc` test with a *modelled* weak table, unless it is rewritten for the hook of WP1. The runtime test covers the real table |
| Accept | Green on clean code with 20,000 cases once; each test fails on its planted defect (D02, D03, D05, D06, D07, D10); under 10 CPU s with 256 cases |
| Risk | WP1 changes set and frozenset internals, so the exhaustive set tests need adjustment. Tests share one heap per process; a check inside a callback aborts instead of failing |

### WP8 `gc-stress` in CI, nightly job (P1, ADR 0008)

| Field | Content |
|---|---|
| Kind | Test, CI |
| Files | `scripts/gc-stress/cover.py` with [`cover-new-cases.patch`](evidence/property/gcstress/cover-new-cases.patch) (`c_atexit_callback`, `c_weakref_in_del`) and a new case: old dict and set in a young holder, 20,000 entries; `scripts/gate.sh` |
| New file | `.github/workflows/nightly.yml` |
| Nightly | Corpus and `gc-stress` at period 10; Hypothesis without `CI`, 20 minutes |
| Docs | `docs/gc-diagnostics.md` says 25 cases; the script has 54 |
| Accept | 57 cases pass at period 100 in T1 and at 0, 100 and 10 at night; the new cases fail on `f567611`; a failed night uploads the artifacts of section 9 |
| Risk | Small tables do not crash even when freed (0 of 5 at 1,000 entries), so the case must stay large |

### WP9 Five `pon-gc` tests and the pointer fix (P1, ADR 0008)

| Field | Content |
|---|---|
| Kind | Test; one word of production code |
| Files | `pon-gc/src/lib.rs`: tests from [`gaps-all.patch`](evidence/mutants/gaps-all.patch) (99 lines); `Span::new` with [`miri-provenance-fix.patch`](evidence/miri-loom/miri-provenance-fix.patch) |
| Accept | Five tests pass; they detect 25 of the 35 known gaps |
| Risk | None known. WP1 touches the same file |

### WP10 Warning count (P1, ADR 0007)

| Field | Content |
|---|---|
| Kind | CI |
| Files | `scripts/gate.sh`; a small committed count file (new) |
| Change | Count compiler warnings of the two library crates: 1 in `pon-gc` and 14 in `pon-runtime` today (M). A higher number fails; a lower one must be committed. Deny a small list of Clippy lints in `pon-gc` first; how many places the list touches is not measured |
| Expected | A root function that is no longer called shows up as an unused-code warning, as D08 does |
| Accept | Removing one `gc_held_roots()` call in `collect_impl` makes the step fail |
| Risk | A new nightly changes the count. Update it with the toolchain |

### WP11 Remove the template fuzzer (P1, ADR 0007)

| Field | Content |
|---|---|
| Kind | CI |
| Files | `pon-conformance/src/fuzz.rs` (delete); `pon-conformance/src/main.rs` (`SuiteName::Fuzz`, `--seed`, `--count`); `scripts/gate.sh` (`fuzz`, `tier0diff`); `.github/workflows/conformance.yml` ("Fuzz smoke") |
| Docs | `README.md`, `docs/contracts/conformance.md`, `docs/codebase/workspace-map.md` |
| Accept | No text mentions the suite, except ADR 0004 and history |
| Alternative | Keep it and apply [`fuzz-exit-and-env.patch`](evidence/differential/fuzz-exit-and-env.patch) (11 lines), so that it can fail |
| Risk | Its `match`, generator and closure templates have no twin in Hypothesis. The corpus covers these; it found nothing in 2,700 programs |

### WP12 Small runtime fixes (P1, amendment to ADR 0004)

| Defect | Target | Evidence |
|---|---|---|
| `pon run FILE` ends with 1 for `sys.exit(7)` and `sys.exit()` | `run_command` in `pon/src/cli.rs` turns `SystemExitRequested` into text, so `pon/src/main.rs` cannot see it (S) | [`exit_forms.py`](evidence/defects/findings/exit_forms.py) |
| A failed import raises `ImportError` in place of the original | `load_source_module` in `pon/src/run.rs`; `SourceModuleLoader` in `pon-runtime/src/import.rs` | [`import_exc/`](evidence/defects/findings/import_exc/) |
| `1 ** 2**40`, `5 >> 2**70` raise `ValueError` | `pow_int`, `shift_int` in `pon-runtime/src/abi/number.rs` | [`pow_shift.py`](evidence/defects/findings/pow_shift.py) |
| `__context__` can form a cycle | `set_exception_links` in `pon-runtime/src/abi/exc.rs` | [`context_cycle.py`](evidence/defects/findings/context_cycle.py); add [`D12.py`](evidence/defects/triggers/D12.py) as a regression test, because no selected check finds D12 |
| `marshal.dumps` fails for a slice in a set; equal nested sets differ | `object_sort_key` in `pon-runtime/src/native/marshal.rs` always uses version 2 | [`slice_set.py`](evidence/fuzz-asan/repro/slice_set.py), [`nested_sets.py`](evidence/fuzz-asan/repro/nested_sets.py) |
| Nested source aborts the process | `parse_module_source` (`pon-ir/src/parse.rs`), `lower_source` (`pon-ir/src/lower.rs`), `compile_source` (`pon-runtime/src/dynexec.rs`). First find which stage overflows. Raise `SyntaxError` or `RecursionError` | [`deep.py`](evidence/fuzz-asan/repro/deep.py) |
| `repr(slice(1, 2))` is `<object>` | Fallback in `pon-runtime/src/native/builtins_mod.rs`; `types/slice_.rs` | [`slice_repr.py`](evidence/fuzz-asan/repro/slice_repr.py) |
| `time.process_time()` raises `OSError` on Linux | `CLOCK_PROCESS_CPUTIME_ID_VALUE` = 12 in `pon-runtime/src/native/time.rs`; use the constant of `libc` | `python -c` one-liner |
| `import ctypes` fails on Linux | `ctypes_dlopen_entry` in `pon-runtime/src/native/big_cext.rs`; [compatibility.md](compatibility.md), section 7 | - |
| `bytearray([1, 2, 3])`, `array * int`, `array + array` raise `TypeError` | Not analysed | [compatibility.md](compatibility.md), section 3 |

| Field | Content |
|---|---|
| Kind | Runtime behaviour. One commit and one corpus or CLI test per line |
| Accept | Same result as CPython 3.14; exit status equal in all 11 forms |
| Risk | Scripts may rely on the exit status 1. Mention it in the release text |
| Note | Still present on the combined build, except the slow `frozenset(range(n))`: 21 s for 20,000 elements on `f567611`, 0.014 s with WP1 ([`build_time.py`](evidence/fuzz-asan/repro/build_time.py)) |

### WP13 Weekly ASan and advisories (P2, ADR 0008)

| Field | Content |
|---|---|
| Kind | CI, optional diagnostics |
| Files | [`asan-slot-poison.patch`](evidence/fuzz-asan/asan-slot-poison.patch), which already contains `asan-stack-scan.patch`: `pon-gc/src/lib.rs` (`Span::new`, `alloc_small`, `sweep`, `collect_stack_range_roots`), `pon-runtime/src/stackmap.rs` (`scan_stack_mixed`, `walk_fp_chain_in_bounds`, `visit_precise_roots`); 53 lines |
| New files | `.github/workflows/weekly.yml`; `scripts/asan.sh` with the settings of section 7 and the list of skipped tests (one today) |
| Tools | `-Zsanitizer=address` of the pinned nightly; `cargo-deny` for advisories. Neither changes `Cargo.lock` |
| Production effect | The patches add the first `#![feature]` lines to Pon. Put them behind a `cfg` that only the job sets, so that ordinary builds need no nightly feature. That variant was not built |
| Accept | Reports the young-holder defect on `f567611` and nothing outside the list after WP1; under 120 minutes |
| Alternative | Valgrind on the release binary: no patch, no build, 3,227 CPU s, misses freed slots |

### WP14 Loom on real code (P2, ADR 0008)

| Field | Content |
|---|---|
| Kind | Test; import switches in production files |
| Files | [`loom-switch-handshake.patch`](evidence/miri-loom/loom-switch-handshake.patch): `pon-gc/src/handshake.rs`, `pon-gc/Cargo.toml`, `Cargo.toml` (31 lines); [`loom-extract-signal.patch`](evidence/miri-loom/loom-extract-signal.patch): moves the pending-signal state from `native/signal.rs` to `native/pending.rs` |
| Tests | [`loom_handshake.rs`](evidence/miri-loom/pon-gc-tests/loom_handshake.rs), `loom_feedback.rs` (WP2), [`loom_signal.rs`](evidence/miri-loom/standalone/tests/loom_signal.rs) |
| Also | `fetch_or(AcqRel)` in `mark_signal_pending` (`native/signal.rs`), one word. Delete `pon-gc/tests/loom_barrier.rs`, which checks a copy of a mode that is never on. Add the plain two-thread handshake test from [`gc_triggers.rs`](evidence/defects/triggers/gc_triggers.rs) first |
| Dependency | None new; `loom` is a development dependency today. It becomes a target dependency under `cfg(loom)` only |
| Accept | Release code of `pon-gc` unchanged (M for the handshake switch); models under 5 CPU s |
| End of the trial | After six months. Keep it if it found or prevented one defect, or if it checked a protocol change. Otherwise remove the switches |
| Risk | Loom gave one false alarm. `pon-runtime` as a whole was never built with `cfg(loom)`; the models include single files |

### WP15 Optimizer thresholds (P2, ADR 0007)

| Field | Content |
|---|---|
| Kind | Optional diagnostics, CI |
| When | In the change that turns the optimizer on by default, not before |
| Files | `pon-runtime/src/abi.rs` (`maybe_queue_tierup`, `pon_tierup_bump_call`, `pon_osr_poll`) from [`hot-tier-switch.patch`](evidence/differential/hot-tier-switch.patch), without its log |
| CI | T2: corpus and Hypothesis with `PON_OPTIMIZE=1 PON_SYNC_TIERUP=1` and thresholds at 1 |
| Docs | `docs/contracts/jit-tiering.md` |
| Accept | D11 is found by Hypothesis; 172 CPU s for the corpus (M) |
| Risk | Two variables read at run time. Bench must stay within noise |

### WP16 Bench comparison (P2, ADR 0007)

| Field | Content |
|---|---|
| Kind | CI, benchmark |
| Files | `pon-conformance/src/main.rs` (`run_bench_gate`, `measure_bench`, `ensure_bench_runner`, `BENCH_KERNELS`); new programs in `pon-conformance/benches/`; `nightly.yml` |
| Change | Compare two `pon` binaries as in section 10; medians, spread, JSON. Tier comparison becomes an output check |
| Accept | Same binary twice: no warning. A build with a planted 30% slowdown fails |
| Risk | Noise on CI machines; hence the two weeks of reports only |

### WP17 Import time (P2, own design note if the fix is large)

| Field | Content |
|---|---|
| Kind | Production change after profiling |
| Files | Candidates only: `pon-codegen/src/isa.rs` (`make_shared_flags`), `pon-runtime/src/stackmap.rs` (`register_stack_map_index`, `StackMapIndex::insert`) |
| Goal | `import json` (2.4 s) and `import dataclasses` (5.1 s) at least five times faster (E, a goal and not a promise) |
| Accept | Measured share of each cause before a change; if the verifier is turned off in release builds, it stays on in debug builds and CI |
| Why here | Every check that starts Pon pays this cost: 20 programs use 134 of the corpus' 156 CPU s |

### Open defects without a package

The numbers are those of [baseline.md](baseline.md), section 8. This plan does not
schedule them. They need a decision before WP12 ends, because some hang a program.

| Defect | Proposal (E) |
|---|---|
| B1, remaining cause: a young dead object is kept but not traced | With WP8: the rule for finalizers holds, and its stress case guards it. Tracing kept objects is the full repair |
| B11 weak references are never freed; B12 a dict that grows during iteration; B13 `__del__` that joins a thread hangs; B14 `gc.disable()`; B15 threads at exit, `interrupt_main()` | Next runtime package, one test each; B13 and B15 need a design decision first |
| B17 huge sizes abort | With the memory policy of section 15 |
| B20 `locals()`, `assert` | Next compiler package |
| B22 blocked C call, B23 `dlclose` after a failed load, B24 threads made by C | Read in source only. First write the failing test, then decide |

## 13. Rejected and deferred tools

"Read" means judged from documentation and Pon's source, not tried on Pon.

### Deferred

| Tool | Why not now | Evidence that reopens it |
|---|---|---|
| Kani | No real defect. It alone found D12, which a five-line test covers; one false alarm, one compiler error, up to 13.4 GB | A pure function over full 64-bit values with real risk that cannot be listed |
| Miri job | One formal finding. Sees freed objects only above 1 KiB | More unsafe pointer code in `pon-gc`, or the first defect Miri alone would show |
| cargo-mutants | Weak tests, no defects. In `pon-runtime` it skips 54% of the function lines, costs 35-190 s a mutant, and half of a sample survived the crate's own tests | A rewrite of `pon-gc`, or support for `unsafe fn` |
| ThreadSanitizer | Not tried. Generated code is not instrumented; needs a rebuilt standard library | A data race found by other means, or real-code tests of `sync.rs` without generated code |
| Fault injection | Heap exhaustion ends the process by design; no defect asks for it | A decision that running out of memory must raise `MemoryError` |
| cargo-nextest | Same CPU time (517 against 501 s); loses the failing input too | Aborts that hide other failures more than once a month |
| pyperformance, pyperf | Read. Import time and missing features would dominate | WP17 done, and the package installs on Pon |
| Test of a real extension package | Read. The contract has open points | A package that a user needs |
| Proptest `fork` | 4 packages; helps only after an abort | Use by hand today |

### Rejected

| Tool | Reason | Evidence that reopens it |
|---|---|---|
| cargo-fuzz as a job | 3 minor defects in about 30 minutes of fuzzing; 900 CPU s to build; plain tests cover them | Pon reads another binary format from untrusted input |
| Bolero | Read. Section 5 | Kani and fuzzing both adopted for the same harness |
| AFL++, AFL.rs | Read. Overlap with cargo-fuzz. AFL++ is AGPL since 5.00c | A target that must run in its own process at high speed |
| libFuzzer directly | Read. cargo-fuzz uses it | - |
| Atheris | Read. Measures coverage of CPython, not of Pon; Linux x86-64 wheels only | - |
| Template fuzzer | 0 of 12 planted defects; cannot fail | - |
| QuickCheck | Read. Nothing beyond proptest | - |
| rstest, pytest | Read. No missing capability | - |
| proptest-state-machine | Same defects, same shrinking, 14 packages, 65 lines instead of 26 | A model where most random steps are invalid |
| Hypothesis stateful | Read. The tests already generate steps and compare after each | As above |
| Shuttle | 17 packages; same result as Loom on the one case; cannot see weak memory effects | A protocol too large for Loom, such as the timed wait queue |
| Stateright, TLA+, Quint | Read. They check a second description, not the code. Loom reads the real one | A new protocol between threads or processes, before it is written |
| CrossHair | Read. Analyses Python code, cannot look into Pon | - |
| Z3 | Five lemmas about set removal hold, but nothing ties them to the code | A new removal rule, or a new inline arithmetic rule for all 64-bit values; by hand |
| cvc5, Bitwuzla | Read. Only a second opinion on Z3 | Z3 gives no answer to a needed question |
| Varisat | Read. No release since 2020 | - |
| Verus | Not tried, the download was refused. Read: raw pointers only partly supported, second compiler | The index table becomes one pure module shared by dict, set and frozenset, and has another defect |
| gdp-wired | Read. First release October 2026, almost daily changes; refuses raw-pointer parameters | A year of stable releases and a rule about budgets or limits |
| Creusot, Prusti, Aeneas, hax | Read. Aimed at safe Rust; own compiler versions | Large safe modules with a formal requirement |
| Lean 4, Rocq | Read. Do not read Rust | A published proof is a goal in itself |
| mutmut, Cosmic Ray | Read. Python only; Pon has little Python of its own | - |
| CodeQL | Read. Does not support nightly features; knows nothing of roots | Support for the pinned toolchain |
| Semgrep | Read. No rule found that knows Pon's roots | A rooting mistake that a text pattern would catch and `tag_discipline.rs` cannot |
| cargo-geiger | Read. Counts `unsafe`, does not judge it | - |
| cargo-audit | Read. Same advisories as cargo-deny | - |
| Ruff, Pyright | Read. Few Python scripts in the repository | - |
| MemorySanitizer, LeakSanitizer, UBSan | Section 7 | - |
| Criterion, Divan | Read. Pon's questions are about whole programs | A Rust function whose speed must be tuned alone |
| dhat, second allocator | Read. Conflicts with the `alloc-stats` allocator, sees spans and not objects | - |

## 14. Proposed amendment to ADR 0004

[ADR 0004](../adr/0004-ratcheted-differential-conformance.md) is accepted and is
not edited here. If the proposal is accepted, add a "Policy update" line with
the date, and this text.

**Add to Decision:**

> 6. The execution modes are the baseline compiler, the optimizing compiler and
>    ahead-of-time compilation. Pon has no interpreter. Each mode is compared
>    with CPython; agreement between modes does not replace that comparison,
>    because they share the IR and the runtime helpers.
> 7. The optimizing compiler needs its own evidence only from the moment it is on
>    by default: the corpus and the generated programs, with thresholds low enough
>    that functions reach it.
> 8. Every expected behavior has a compatibility class: language, CPython detail,
>    implementation-dependent, rebuilt C API, CPython binary, or Pon only. A
>    difference is a defect only where the class promises the behavior.
> 9. Every program in the corpus folder is listed or named as a known failure. A
>    file that is neither fails the suite.
> 10. There are no silent skips. A skip, an exclusion and an intentional
>     difference each carry a reason and are counted. They are never counted as
>     passes.
> 11. The JIT corpus also runs with forced collection and poisoned memory.

**Change in Decision 5:** replace "fuzz" by "generated programs", because the
template fuzzer is removed.

**Add to Consequences:**

> - A new corpus file without an entry makes the gate fail.
> - Generated programs come from Hypothesis, which runs in CPython and drives Pon
>   as a process.
> - An intentional difference is approved by someone other than the author of the
>   change.

**Reason.** 22 of 263 programs were in no suite and five of them showed real
defects; the fuzz step returned success on differences; and forced collection
found a use after free in a program that passes without it (M).

## 15. Profiling, faults and small code changes

**Memory profiling (S).** This is not memory safety. Keep what exists: `PON_GC_STATS`
at run time, the `alloc-stats` feature at build time, and the growth tests in
`pon/tests/run_cli.rs`.

| Measure | Available |
|---|---|
| Peak RSS, live heap, objects by type | Yes; process totals on Linux only (`pon-runtime/src/allocstats.rs` reads `/proc`) |
| Total allocation count and rate, GC pause, bytes freed, fragmentation, JIT code size | No. Add pause time and bytes freed to `PON_GC_STATS` when a change needs them |
| Massif, DHAT, Heaptrack, Xcode Instruments | Not tried. They see spans, not Python objects. By hand only; Instruments is the way to go on macOS |

**Faults.** No failpoint crate and no hook in production code. Failures are either
handled or end the process on purpose:

| Failure | Behaviour | Action |
|---|---|---|
| The collector's heap cannot grow | Process ends (`handle_alloc_error`, `pon-gc/src/lib.rs`) (S) | State it in the [GC contract](../contracts/gc-threading.md) |
| One request whose size the program chose | `MemoryError` for repetition, abort in 6 of 8 other cases (M) | Should raise. Test table from [`huge_size.py`](evidence/baseline/huge_size.py) |
| Tier 1 cannot compile, or has no worker | Stays on the baseline; tested in `pon-jit/src/tierup.rs` (S) | None |
| Rust panic in a wrapped helper | Becomes a Python error (`catch_object_helper`, `pon-runtime/src/abi.rs`) (S). State afterwards not tested | One test, which the [ABI contract](../contracts/runtime-abi.md) already asks for |
| Exception in `__del__`, in a thread or in an `atexit` callback | Reported; the program continues (M) | None |
| Module body raises | Wrong exception type (M) | WP12 |
| A thread never reaches a safepoint | Collection waits for ever (S) | Known limit |

**Small changes that help more than a tool (E).** None needs a new framework. Each
belongs to the package that touches the code:

| Change | Helps |
|---|---|
| Finalizers that always leave a block safe to trace | Removes a class of use after free (WP1) |
| `Rooted`, `HeldRoots` for values held across a collection; unsafe versions of `exact_tuple_mut` and `list_storage_mut` | Missing roots, the largest family |
| `HELPERS` rows generated from the function type | Wrong signature cannot compile |
| Thresholds of the optimizer as one test setting | Mode comparison (WP15) |
| Printed or documented seed for every generated test | Repeatable failures (WP8) |

Not proposed: injectable allocators or schedulers, and a rewrite of the runtime
for the sake of a verifier. No defect found here needs them.

## 16. Limits

- Nothing was measured on macOS or arm64. The missed signal of WP14 can occur on
  arm64 only, and was not observed.
- All costs come from one machine. CI runners were not used, except for the job
  times in section 9.
- The planted defects were known when some of the tests were written.
- On the combined build ASan was not run, and the `array` operators were not rerun.
- Days, scores, limits and retention times are estimates or choices.
