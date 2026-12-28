# Verification of Pon: recommendation

**Keep the tools Pon has, run all of them, and repair the checks that cannot
fail.** New tools add little. The five most urgent items are defects, not tools.

This is a proposal. Nothing in it is implemented; two of the defects are fixed in
open pull request 44. Measurements are for commit `f567611` on Linux x86-64. Pon
has **no interpreter**: it has a baseline compiler, an optimizing compiler (off
by default) and ahead-of-time (AoT) compilation.

## The minimum sufficient set

| Concern | What checks it | New |
|---|---|---|
| Language correctness | Corpus of 263 programs against CPython 3.14; Hypothesis against CPython | List the 22 programs that no suite runs. Five of them show five real defects |
| Runtime correctness | `cargo test`, proptest | Exhaustive tests for small cases; plain threaded tests on the real code |
| Memory safety | Forced collection with poisoned memory | AddressSanitizer once a week. Rule: a finalizer leaves an object that is safe to trace |
| Collector | Object graphs in proptest, `scripts/gc-stress` | Finalizers and weak references in the graphs; `gc-stress` and the corpus under stress in CI |
| Compiler | Comparison with CPython, JIT and AoT floors, limit values for each inline path | Low thresholds and generated programs, only when the optimizer becomes the default |
| Native interoperability | 26 C API tests | Type check when a C member is read |
| Python compatibility | Classes that say what a difference means; CPython's own suite with floors | Protect 45 more passing modules; no skip without a reason |
| Performance | The existing bench | Compare with the previous version, medians, warn at 10%, fail at 25% |

It needs no production dependency and no new package in `Cargo.lock`. Pull requests
cost about 3 more CPU minutes with release builds. CI uses debug builds, where
the estimate is 5.5.

**First:** merge pull request 44 (use after free), then fix the inline cache that
returns another class's attribute, the freed `__module__` strings, `with a, b:`
that leaves locks held, and `RLock.acquire` that ignores its arguments. Then
complete the corpus and put forced collection into CI.

**Do not adopt:** Bolero, cargo-fuzz as a job, Shuttle, Stateright, TLA+, Quint,
solvers as standing tools, formal proof tools. **Wait with:** Kani, a Miri job,
ThreadSanitizer, cargo-mutants. **Remove:** the template fuzzer, which reports
success when programs differ. Loom is a trial of six months.

## Where to find what

| # | Deliverable | Place |
|---:|---|---|
| 1 | Architecture and baseline | [baseline, 2 to 4](baseline.md#2-architecture) |
| 2 | Compatibility matrix | [compatibility, 2 and 3](compatibility.md#3-compatibility-matrix) |
| 3 | Invariant catalog | [baseline, 5](baseline.md#5-runtime-invariants) |
| 4 | Unsafe code, native boundary | [baseline, 6](baseline.md#6-unsafe-code-and-native-boundary) |
| 5 | Twelve-layer matrix | [plan, 2](plan.md#2-decision-matrix) |
| 6 | Property-testing tools | [plan, 4](plan.md#4-property-testing-tools) |
| 7 | Bolero, proptest, cargo-fuzz | [plan, 5](plan.md#5-bolero-proptest-and-cargo-fuzz) |
| 8 | Collector | [plan, 6](plan.md#6-collector-strategy) |
| 9 | Memory safety | [plan, 7](plan.md#7-memory-safety-strategy) |
| 10 | Differential testing, test classes | [compatibility, 4 and 5](compatibility.md#5-differential-testing-against-cpython) |
| 11 | Equivalence of the modes | [compatibility, 6](compatibility.md#6-equivalence-of-the-execution-modes) |
| 12 | Compiler transformations | [plan, 8](plan.md#8-compiler-transformations) |
| 13 | Native interoperability | [compatibility, 7](compatibility.md#7-native-interoperability) |
| 14 | Experiments | [experiments](experiments.md), [scripts and patches](evidence/README.md) |
| 15 | Cost and benefit | [plan, 3](plan.md#3-cost-and-benefit) |
| 16 | Recommended stack | [plan, 9](plan.md#9-recommended-stack-and-schedule) |
| 17 | CI schedule | [plan, 9, "Tiers"](plan.md#tiers) |
| 18 | Performance | [plan, 10](plan.md#10-performance-regression) |
| 19 | OMP2 boundary | [compatibility, 8](compatibility.md#8-omp2-boundary) |
| 20 | Decision records | [ADR 0007](../adr/0007-layered-verification.md), [ADR 0008](../adr/0008-collector-and-memory-safety-verification.md), [amendment to 0004](plan.md#14-proposed-amendment-to-adr-0004) |
| 21 | File-level plan | [plan, 12](plan.md#12-work-packages) |
| 22 | Backlog | [plan, 11](plan.md#11-backlog) |
| 23 | Rejected and deferred tools | [plan, 13](plan.md#13-rejected-and-deferred-tools) |

Defects are in [baseline, 7](baseline.md#7-historical-defects) (51 historical) and
[baseline, 8](baseline.md#8-open-and-newly-confirmed-defects) (open). Profiling,
fault injection and helpful code changes are in
[plan, 15](plan.md#15-profiling-faults-and-small-code-changes).

## The 32 questions

| # | Question | Answer |
|---:|---|---|
| 1 | What does Pon use already? | `cargo test`, proptest, Hypothesis, the CPython corpus and suite with floors, two Loom models of copied code, forced collection by hand, a bench. No sanitizer, Miri, Kani or mutation testing |
| 2 | Where is the highest risk? | `pon-runtime`: the list of collector roots, finalizers, trace callbacks, shared caches, the C API. Generated code mostly calls it |
| 3 | Which historical defects could stronger checks have found? | By hindsight, of 51: forced collection and other faults 12, comparison with CPython 8, resource checks 7, stateful tests 6, properties 5 |
| 4 | Is proptest the best Rust framework? | Yes for Pon. It is there, and it finds what its generators cover. The gaps were in the generators |
| 5 | Can Bolero reduce duplicate harnesses? | Little. Its one gain is sharing with Kani, which is not adopted. Read, not tried |
| 6 | Where is cargo-fuzz preferable? | For raw bytes into Pon's own decoder (`marshal`), by hand |
| 7 | Is Hypothesis effective for CPython comparison? | Yes, running in CPython and driving Pon as a process. It needs new random programs at night; CI repeats the same ones |
| 8 | Which CPython tests apply? | 514 of 749 modules can be compared; 79 pass with evidence; 125 are excluded with a reason |
| 9 | Which compatibility contract? | Python 3.14 language and library rules are binding. CPython details are recorded, not required. Rebuilt C extensions only; no CPython binaries |
| 10 | Which collector properties suit object graphs? | Reachable objects survive, dead ones go, cycles, finalizers run once and see intact objects, weak references, byte counts |
| 11 | Which justify stateful tests? | Those that need several cycles: ageing, triggering again, delayed release, objects kept by a finalizer |
| 12 | Which properties justify Kani? | None today. It found no real defect, and listing small cases was faster |
| 13 | Loom or Shuttle? | Loom has some value for the stop protocol and the cache, on the real code. Plain threaded tests found the same main defect. Shuttle adds nothing here |
| 14 | gdp-wired? | No. New, changing almost daily, and it refuses raw-pointer parameters. Read, not tried |
| 15 | Is Verus worth it? | No. The defects lie in raw-pointer code and between parts. Not tried: the download was refused |
| 16 | SMT validation of the compiler? | Not practical: most output is calls to helpers without a formal meaning. A table of limit values finds operator errors |
| 17 | Z3 outside development? | No. Not even as a standing development tool |
| 18 | Which memory tools see native paths? | Valgrind sees all code, also generated. ASan sees Rust, not loads in generated code, and C libraries only if rebuilt. Forced collection works everywhere |
| 19 | What stops Miri? | It cannot run generated code, most foreign calls or assembly, so not `pon-runtime`. In `pon-gc` it misses freed objects up to 1 KiB |
| 20 | How to verify machine code? | By its results: CPython, baseline and AoT on the same programs, limit values, Cranelift's own IR verifier |
| 21 | How to show that modes agree? | There is no interpreter. Compare each mode with CPython, because the modes share IR and helpers. No difference in 267 programs, but only 59 reach the optimizer |
| 22 | How to verify native interoperability? | C extensions compiled in tests; a type check in member access; a layout probe with the next table change |
| 23 | What stays development-only? | All of it |
| 24 | What belongs in pull requests? | Tests, properties, exhaustive and threaded tests, corpus with and without forced collection, AoT floor, Hypothesis, CPython suite, warning count |
| 25 | What is scheduled only? | Nightly: new random programs, collection period 10, bench. Weekly: ASan, advisories. Release: all platforms, cargo-mutants on `pon-gc` |
| 26 | What is not worth it? | See "Do not adopt" above; each has its reason in [plan, 13](plan.md#13-rejected-and-deferred-tools) |
| 27 | Can Pon run Python verification tools? | Not today. Hypothesis failed to import on an earlier build, `array * int`, which an older version needs, still fails, and `import ctypes`, needed by Z3's bindings, fails on Linux |
| 28 | Should Pon join OMP2's verification skills? | No change to Pon. It offers commands and exit statuses |
| 29 | Which decision records? | New: 0007 and 0008. Amend: 0004 |
| 30 | Which code changes? | Work packages WP1 to WP17 with files and functions, [plan, 12](plan.md#12-work-packages) |
| 31 | What first? | WP1 to WP5: use after free, inline cache, freed strings, `with a, b:`, `RLock.acquire` |
| 32 | What reopens a deferred tool? | A stated event for each, for example a pure 64-bit function that cannot be listed (Kani), or a data race found otherwise (ThreadSanitizer) |

## Limits

**Not measured or not tried**

- macOS and arm64, for anything here. The reference machine of the study, an Apple
  M1 Pro with 16 GB, was not available.
- CI runners: only existing job times were read. Costs come from one shared Linux machine.
- The added pull-request time in debug builds; it is an estimate.
- Bolero, ThreadSanitizer, Stateright, CrossHair, Creusot, Prusti, Aeneas, hax,
  Lean, Rocq, CodeQL, Semgrep and every other tool marked "Read" in the
  [register](plan.md#13-rejected-and-deferred-tools): judged from documentation. No formal proof was made. The Z3 script checks a model by hand.
- Collector pauses and throughput, allocation rate, fragmentation, JIT memory,
  JIT compile latency, separate timings for calls, exceptions or collections, long
  runs. AoT was timed for 30 small programs only.
- Allocation failure, collector interruption, and shutdown or cancellation of the
  compile worker were not injected or tested under a scheduler.
- A crash of a second thread, seen once under Valgrind, is unexplained.
- Real extension packages, and ASan on the build of pull request 44. Valgrind ran there only on
  the scripts for the two use-after-free defects, and found nothing.

**Weaker than asked for**

- Unsafe code is described by category and by the most dangerous functions. Its
  about 11,000 blocks are not listed one by one.
- Planted defects were chosen by hand. They compare tools and are not a detection
  rate. Benefit and cost scores are given per layer and are judgement; single
  tools have a reason and, where tried, measured costs.
- Causes of historical defects come from commits and pull requests; old commits
  were not rebuilt. Not every one has a regression test
  ([baseline, 7](baseline.md#7-historical-defects)).
- A few checks were not run again on the build of pull request 44. They are marked
  "Not rerun".
- In that build a dead young object is still kept without being traced. The crash
  is gone, but the root cause is not fully removed.
- Several confirmed defects have no work package yet
  ([list](plan.md#open-defects-without-a-package)).

Passing checks are not a proof that Pon is correct.
