# Verification experiments

What was tried on Pon itself, what it found and what it cost. Scripts and patches
are in [evidence/](evidence/README.md).

Every number is **measured** unless the text says *estimated* or *read in source*.

## 1. Setup

| Item | Value |
|---|---|
| Commit | f567611 |
| Machine | x86-64 Linux, 4 cores, 16 GB, shared. **Read CPU seconds; wall times are noisy** |
| Reference | CPython 3.14.0 |
| Release binary | Thin LTO, 16 units (the shipped profile uses fat LTO). 1,123 CPU s, 1,482 MB peak, 36.5 MB. sha256 `d534426b8158463d3c23971ad939df49ab3b75461a107292edeebee7d7204468` |
| Debug binary | 921 CPU s, 1,249 MB peak, 81.5 MB. sha256 `6988c6ca1fa1f2f7410467da4b71c7d618c466f959493366f66d868107ac0ac6` |
| Peak memory | That of the largest single process |
| Repetition | Every defect in the first table of section 3 and most figures were run a second time. Section 6 lists what changed |
| Code under test | The shipped functions, except where section 7 names a copy |

Pon has no interpreter. "Modes" below are the baseline compiler, the optimizing
compiler (off by default) and ahead-of-time compilation.

## 2. Planted defects

Twelve small mistakes (47 changed lines in all), described in
[catalog.md](evidence/defects/catalog.md). They were chosen by hand and the new
tests were written with them in mind. **This compares tools; it is not a
detection rate.** CI today catches 7 of 12.

| Defect | CI today | Also found by | Missed by |
|---|---|---|---|
| D01 stale index of large objects | Existing proptest, case 1-5 | New graph property | Miri (4 cases), Hypothesis with and without GC stress, 54 gc-stress cases. Kani did not finish |
| D02 slot not zeroed | Existing proptest, case 5-24 | New graph property; exhaustive test, case 1; gc-stress at period 10; Hypothesis with GC stress after 627-641 programs; Kani; Miri through the test's own assertion | Hypothesis without stress, 2,600 programs |
| D03 wrong collection trigger | **No** | New graph property, case 1 | Existing proptest in 20,000 cases, gc-stress, Miri |
| D04 lost wake-up | **No** | Plain two-thread test within 8 rounds; Loom in 0.1 s; Miri in 35 of 500 seeds; Shuttle | Corpus, `ft-stress` |
| D05 set removal | Existing proptest, case 2-14 | New set property; exhaustive test, case 3; Hypothesis with 3 of 3 random seeds after 194-1,464 programs; Kani | Hypothesis in CI order |
| D06 dict changed by `__eq__` | **No** | New dict property, case 3-20; Kani | Existing proptest in 20,000 cases, corpus, gc-stress, Hypothesis in 2,600 programs |
| D07 stale set table | One `run_cli` test; Hypothesis, program 106 | New set property, case 1-4; exhaustive test, case 1; Kani | Existing proptest in 20,000 cases |
| D08 missing `atexit` root | **No** (one more compiler warning) | New gc-stress case, also without stress; ASan with slot poisoning on the trigger | 54 gc-stress cases, also under ASan; Valgrind |
| D09 marshal bounds check | Existing proptest, case 47-188 | cargo-fuzz, 20 of 20 seeds, 0.09-1.43 CPU s; Kani | - |
| D10 int against float | Hypothesis, program 140 | New number property, case 9-38; exhaustive test, case 537 | `cargo test`. Kani ran out of memory on correct code |
| D11 shift by 64, optimizer | One `run_cli` test | Hypothesis with thresholds at 1 (program 195; 3 of 4 runs) | Hypothesis with normal thresholds; corpus in every optimizer mode |
| D12 exception as its own context | **No** | Kani; its own five-line trigger | Corpus, Hypothesis in 2,600 programs, gc-stress |

- The template fuzzer found 0 of 12, with 200 programs each.
- cargo-mutants makes only one of the twelve mistakes itself (D02).
- D12 is found only by Kani, which is deferred. It needs an ordinary regression test.
- D08 shows the limit of stress and sanitizers: a program must use the root.

## 3. Real defects

All were reproduced on clean f567611 binaries and compared with CPython. "After
44" is pull request 44 at 41e4336, which contains pull request 43. Both were open
on 2026-12-28. "Not rerun" means that the recorded rerun on that build did not include the check.

| Defect | Found by | Evidence on f567611 | After 44 |
|---|---|---|---|
| **Use after free**: an old dict or set held only by a young dead container | ASan on 3 existing CLI tests; later Valgrind on the same 3 | SIGSEGV in 15 of 15 runs of ordinary Python | **Fixed**: 0 of 15. Valgrind: 0 errors in 8 cases with 100 entries, against 300 or 600 in each before. ASan not rerun |
| **F1**: a weak reference read in `__del__` returns a dead object | Source audit; later the new properties and a gc-stress case | Crash or unrelated keys in 5 of 5; 50 of 50 instances without attributes | **Fixed**: 5 of 5 right; Valgrind 0 errors, against 16 |
| **C1**: the inline cache mixes two types, because every type starts at version 1 (`FeedbackCell`, `pon-runtime/src/feedback.rs`) | Source audit, then Loom at schedule 6; a plain threaded test finds it in 0.2-1.4 ms | `A().tag` gave B's value 3 and 6 times in 60 million lookups on one core, 6 times in 40 million on two | **Present**: a wrong value in round 13,640,802; the run was stopped after 150 s |
| **Freed `__module__` strings** of `io.StringIO`, `pickle.PickleBuffer`, `_curses.window` | Corpus under GC stress 100; a probe found the other two | Another string, 3 of 3 runs; SIGSEGV in the corpus at period 10 | **Present**, all three |
| `with a, b:` does not call `a.__exit__` when `b` fails | Unlisted corpus program | A lock stays held | **Present** |
| Name in `except E as name` stays bound, in functions and modules | Unlisted corpus program | Yes | **Present** |
| `:=` in a comprehension does not bind outside it | Unlisted corpus program | Stale value or `NameError` | **Present** |
| `a, b = iterator` reads to the end | Unlisted corpus program | With an endless iterator memory grows until the process aborts | **Present** |
| `len()` of a `MagicMock` ignores the value set for `__len__` | Unlisted corpus program | Cause open | **Present** |
| `RLock.acquire` ignores its arguments (`rlock_acquire_entry`, `pon-runtime/src/native/thread.rs`) | Source audit | `acquire(False)` waits and returns `True` | **Present** |
| `pon run` ends with 1 for `sys.exit(7)` and `sys.exit()` | Probe | `pon FILE` is right in all 11 forms | **Present** |
| A failed import raises `ImportError` instead of the module's error | Probe | Yes | **Present** |
| Large exponents and shift counts raise `ValueError` when the result is small (`pow_int`, `shift_int`) | Probe | `1 ** 2**40`, `5 >> 2**70` | **Present** |
| `__context__` can form a cycle | Probe | Yes | **Present** |
| Deeply nested source aborts the process | cargo-fuzz after 317 s | 3,917 parentheses compile, 3,952 abort | **Present** |
| `marshal.dumps`: a slice in a set is refused; equal nested sets differ (`object_sort_key`) | cargo-fuzz round trip, under 1 s | Both | **Present** |
| `repr(slice)` is `<object>`; `time.process_time()` raises `OSError` | By eye | Both | **Present** |
| `frozenset(range(n))` is quadratic | By eye | 20.1 s for 20,000 | **Fixed**: 0.014 s |
| Slow imports | Probe | `json` 2.4 s, `dataclasses` 5.1 s; CPython 0.02 s for both | **Present**: 2.4 s and 4.9 s |
| The fuzz step of CI cannot fail | Fake Pon that prints a wrong line | 11 of 20 programs differ, exit status 0 | Not rerun |

Two findings without an observed effect:

| Finding | Evidence | Status |
|---|---|---|
| C2: a signal can stay unnoticed until the next one | Loom at schedule 1. The compiled x86-64 code cannot do it. The ARM code may; not observed | Open; not rerun |
| `Span::new` loses pointer provenance | Miri. The one-word fix gives byte-identical assembly | Open |

**Open question.** One Valgrind run of the test
`blocked_threads_do_not_hold_up_others` ended with SIGSEGV on a second thread. Two
other finished Valgrind runs and 60 ordinary runs did not. The cause is not known.

## 4. Cost and result per tool

"Lines" are harness lines. No tool needed annotations in production code, except
the switches named here. "Packages" are new entries in Pon's `Cargo.lock`.

| Tool | Lines; packages | Build | One run | Peak MB | Found that nothing cheaper found | Decision |
|---|---|---|---|---|---|---|
| `cargo test`, five crates | 0; 0 | not included | 355 CPU s, 345 of them in `pon` | not measured | base line | Retain |
| 22 unlisted corpus programs | 18; 0 | none | not measured alone | 226 | 5 real defects | Adopt |
| Corpus floor, GC stress 100 and poison | 0; 0 | none | 130 CPU s, release | 215 | Freed `__module__` strings | Adopt |
| New properties | 929; 0 | 29 CPU s to rebuild pon-runtime's tests | about 1 s at 256 cases | not measured | D03, D06 | Adopt |
| Exhaustive and boundary tests | 234; 0 | as above | under 6 s (removal with 4 elements: 35 s more) | 17 | none, but D05, D07 and D10 at once | Adopt |
| Plain threaded tests | about 80; 0 | small | about 5 s | not measured | C1, D04 | Adopt |
| Two gc-stress cases | 23; 0 | none | see section 5 | 70 | D08 | Adopt |
| Five tests from the mutation run | 99; 0 | none | under 1 s | not measured | none; close 25 test gaps | Adopt |
| Hypothesis against CPython | already in CI; 0 | none | 224 CPU s; 11 programs per CPU s | not measured | D10, before the new property existed | Retain, extend |
| AddressSanitizer, CLI tests | 53 in the product; 0 | about 1,110 CPU s | 835 CPU s (2.4 times plain) | 1,403 | none; Valgrind finds the same crash | Adopt, weekly |
| Valgrind 3.22, CLI tests | 0; 0 | none | 3,227 CPU s | not measured | none | By hand |
| Loom 0.7.2, real code | 236, and 48 lines of switches, one file moved; 0 | about 26 s wall | about 1 s | 57 | C2 only | Trial |
| Miri, 27 pon-gc tests | 1 word; 0 | about 47 CPU s once | 14-17 CPU s | 218 | the provenance finding | Fix now, job deferred |
| Kani 0.69.0 | about 630; 0 | 385 CPU s first, then 15 per harness; 461 MB tool | 4-194 CPU s per harness | 262-4,333 | none | Defer |
| Z3 5.5.0 | 80; 0 | none | 0.2-0.3 s | 73 | none; a model, not the code | Reject as a standing tool |
| Verus | - | download refused | not measured | - | - | Reject |
| cargo-mutants 27.1.0, pon-gc | 13; 0 | in the run | 447 mutants, 630 s wall, 1,495 CPU s | 4,100 | no defect | By hand |
| the same, pon-runtime | 13; 0 | 290 s wall | 35 s a mutant, about 190 s with the tests of `pon`; 17,843 mutants | not measured | no defect | Defer |
| cargo-fuzz, 2 targets | 147; 0 (separate lockfile) | 902-980 CPU s, 4.1 GB | 1,064-5,715 inputs per second | 561-999 | nesting abort, two marshal defects | Reject as a job |
| proptest-state-machine 0.9.0 | 65 against 26; 14 | not measured cleanly | same as a step vector | not measured | none | Reject |
| Shuttle | 23; 17 | not measured | 100,000 schedules in 0.6 CPU s | not measured | none | Reject |
| cargo-nextest 0.9.154 | 0; 0 | ready-made 37 MB program | 517 CPU s against 501 | not measured | none; keeps other results after an abort | Defer |
| Template fuzzer | in CI today | none | 5.7 CPU s for 50 programs | not measured | 0 differences in 2,700 programs | Remove |

### Quality of failures and upkeep

| Tool | Failing example | Reproducible? | Upkeep |
|---|---|---|---|
| proptest | 1-8 steps for D05-D07, one pair for D10. Poor for D02: 16-115 nodes | Yes, by seed; the gate fixes seed 42. An abort loses the input | Low: same style as today |
| Exhaustive tests | Prints the table and the wrong element | Always | Low; tied to private set functions |
| Hypothesis | 1-3 set operations. The integer test always prints its 35 operations | Yes. CI repeats the same 200 programs per test, so it misses D05 | Low |
| Corpus under stress | A named program and its wrong output | Yes for this defect | None |
| Threaded tests | "Wrong descriptor" or a timeout, no schedule | 5 of 5 runs for C1 and D04 | Low |
| Loom | "Deadlock" and thread ids, no schedule by default. One false alarm | Yes | Medium: a second type set in each file, about 20 copied lines |
| ASan | Reading and freeing function with lines | 3 of 3 | Medium: nightly features and run options; one CLI test must be skipped |
| Kani | Name of the assertion; values as raw bytes, 4-5 times slower. One false alarm, one compiler crash | Yes | High: up to eight stubs per harness |
| cargo-fuzz | 1 byte for D09; 1,275 bytes for the nesting abort | Yes, by file | Medium: a second crate |
| cargo-mutants | One changed line. 35 of 92 survivors were real gaps | Yes, 3 other seeds gave the same 92 | High: somebody reads the survivors |

## 5. Execution modes and stress

267 programs: 245 listed and 22 unlisted. Output, errors and exit status must
equal CPython's.

| Mode, release binary | CPU s | Programs that differ from CPython |
|---|---|---|
| Baseline, two runs | 156, 170 | 5, all unlisted |
| Optimizer: synchronous, background, thresholds at 1 | 178, 166, 172 | the same 5 |
| GC stress 1000 / 100 / 10, with poison | 157 / 168 / 264 | the same 5; `pickle_buffer` too at 100 and 10 |
| Ahead of time, 30 programs | build 32, run 0.4 | 0 |

- The optimizer changed no result, but only 59 of 267 programs reach it. With
  thresholds at 1 it is 157.
- Hypothesis on clean code, about 300 s each: 3,500 programs in the default mode,
  3,400 with thresholds at 1, 3,200 with GC stress 100. No difference.
- Optimizer speed-up, geometric mean of wall time: 1.42 on 7 bench kernels, 1.06
  on 8 ordinary programs. The medians of two equal runs differed by up to 7%.

| `scripts/gc-stress/run.sh`, 54 cases, CPU s | Period 0 | 100 | 10 |
|---|---|---|---|
| Debug | 59 | 85 | 329 |
| Release | 32 | 36 | 64 |

**Budget note.** The corpus floor costs 231 CPU s on a debug binary without stress;
with stress it was measured only on the release binary (130). CI runs debug
binaries. Stress on the corpus plus gc-stress at periods 0 and 100 can therefore
exceed five CPU minutes there (*estimated*). Period 10 alone does.

## 6. Corrections

The second run changed these first conclusions. The tables above already use the
corrected version.

| First conclusion | Correction |
|---|---|
| Loom is needed to find C1 and D04 | Plain threaded tests find both at once. Only C2 needed Loom |
| Only ASan shows the use after free | Valgrind shows it in the same three tests, without a patch. Poison, stress and `MALLOC_PERTURB_` do not at 100 or 1,000 entries |
| An ASan job costs 835 CPU s | That leaves out the build. About 1,950 in all |
| 5 of 52 CLI tests fail under ASan because of the tool | That run lacked two options. With `quarantine_size_mb=16` and `allocator_may_return_null=1` only `deep_native_recursion_raises_recursion_error` still fails; the other 51 passed with a trial fix of the use after free |
| CI misses D10 | The Hypothesis step finds it, so CI catches 7 of 12, not 6 |
| Unpacking an endless iterator hangs | Memory grows until the process aborts |
| All 245 listed programs pass | Only when the repository has a `target` directory; without it five more differ |
| The exhaustive insertion test covers growth | It never reaches the step to 16 buckets. Add a test for it |
| Kani harness g3 protects marking | It checks `classify_pointer`; marking uses `mark_pointer`. It also never finished |
| The first F1 program shows broken objects | It held them strongly, so it printed "broken 0". `f1_weak_only.py` replaces it |

## 7. Limits

- **Models and copies.** The Loom model of the stop protocol copies about 20 lines
  of `pon-runtime/src/sync.rs`. The signal model tests code moved to a new file.
  The F1 test in pon-gc models the weak table; the one in pon-runtime uses the real
  one. The Z3 script is a hand-written model.
- **Platforms.** Nothing ran on macOS or on ARM.
- **Reach.** ASan does not see loads made by generated code. Miri cannot run
  pon-runtime, and it misses a use after free of objects up to 1 KiB. cargo-mutants
  skips every `unsafe fn`: 54% of the function lines in pon-runtime, 81% in
  `types/set_.rs`.
- **Unknown defects.** 20,000 cases of each new property and the marshal fuzz
  target (3.4 million inputs) found nothing beyond this list. Runs were short: at
  most 10 minutes per fuzz target and 5 minutes per generator.
- **Not run:** the full CPython suite, the ahead-of-time parity gate (stopped after
  9.6 GB of output), GC stress at period 1, ASan with the corpus or the optimizer,
  ThreadSanitizer, C1 through a C extension.
- **Use after free, after 44:** finalizers now leave empty tables. The collector still
  keeps a young unreached object without tracing it (*read in source*, `sweep` and
  `collect_pending_finalizers` in `pon-gc/src/lib.rs`), so the crash is fixed but not
  every cause of it.
- **After 44:** only the rows marked "Fixed" or "Present" in section 3 were run on
  that build. The planted defects and all costs are from f567611.
