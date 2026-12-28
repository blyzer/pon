# Python compatibility and differential testing

What Pon promises, what the evidence shows, and how to compare Pon with CPython,
its own execution modes and native code. Proposal, not a contract: the binding
texts stay [conformance](../contracts/conformance.md),
[C API](../contracts/capi.md), [AoT](../contracts/aot.md) and
[tiering](../contracts/jit-tiering.md). Commit `f567611`, Linux x86-64.

Labels: **M** measured, **S** read in source, **E** estimated or judged.

## 1. Summary

| Question | Answer |
|---|---|
| Target | Python 3.14. The library and tests are CPython `v3.14.0`; the reference may be any stable 3.14.x (S, `pon-conformance/src/suite.rs`, `validate_python314_version`) |
| Engines | Baseline compiler, optimizing compiler (off by default), ahead-of-time (AoT). **There is no interpreter** (S, [ADR 0002](../adr/0002-shared-ir-native-execution.md)) |
| Best evidence | 245 corpus programs with byte-exact output. All 245 pass in the default mode (M; five of them need an existing `target` directory) |
| Broad evidence | CPython's own suite: 79 of the 514 comparable modules match with at least one successful test, 15% (M) |
| CPython binaries, `abi3` | Not supported, on purpose ([ADR 0001](../adr/0001-extension-compatibility-tiers.md)) |
| Main gaps in the method | 22 corpus programs that no suite runs, a fuzz step that cannot fail, 45 passing modules without protection, skip reasons that are thrown away |

Pon is not a drop-in replacement for CPython today. Language compatibility says
nothing about native extensions; the two are tracked apart below.

## 2. The compatibility contract

Each expected behaviour belongs to one class. The class decides what a
difference means.

| Class | Meaning | A difference is |
|---|---|---|
| **L** language | Stated in the Python 3.14 language or library reference | a defect or a missing feature |
| **C** CPython detail | True of CPython, not promised by the reference | allowed; record it if a test sees it |
| **I** implementation-dependent | The reference leaves it open (set order, `id()`, finalizer timing) | allowed; do not compare without normalizing |
| **A** C API, rebuilt from source | The subset in `docs/contracts/capi.md` | a defect inside the subset, otherwise unsupported |
| **B** stable ABI or CPython binary | Not promised | not a defect; must fail with a clear error |
| **P** Pon only | Modes, `pon` commands, AoT limits | judged against Pon's own contracts |

When the reference and CPython disagree, or the reference is silent, call it
"reference ambiguity" and decide once, in the ledger (section 4).

**Version mismatch (S).** Pon reports 3.14.6 (`pon-runtime/src/native/sys.rs`,
`VERSION_INFO_MICRO`), CI compares with 3.14.0, and `aot-parity.json` was made
with 3.14.8. The comment in `sys.rs` says the constant must equal the
reference's version. No listed program detects that it does not. Report the
vendored version, 3.14.0, or drop the comment.

## 3. Compatibility matrix

"Corpus" is the byte-exact floor. "Suite" is CPython's own module in the CI run
of `f567611` (run 52204252039, debug build, CPython 3.14.0, 120 s limit). "n IDs"
counts test IDs with another outcome than in CPython; it also includes tests
that Pon skips. The status words are judgement (E); the evidence is measured
unless a source file is named.

### Language and object model

| Area | Class | Status | Evidence and known gaps |
|---|---|---|---|
| Valid syntax | L | Broad | Parser runs as `PythonVersion::PY314` (`pon-ir/src/parse.rs`). Corpus covers `match`, `except*`, type aliases, t-strings. `test_patma` 51 IDs, `test_tstring` 10 |
| Rejecting invalid syntax | L, message text C | Partial | `test_syntax` stops at import. 3,952 nested parentheses abort the process instead of raising |
| Control flow, scopes, comprehensions | L | Partial | `with a, b:` can skip `a.__exit__`; the name of `except ... as name` stays bound to the exception; `:=` in a comprehension does not bind outside; `a, b = iterator` reads to the end. `test_named_expressions` 44 IDs |
| Exceptions | L | Partial | Corpus. `__context__` can form a cycle; a failed import raises `ImportError` instead of the original exception. `test_raise` 16 IDs, `test_exception_group` 24, `test_with` 16 |
| Generators, async | L | Partial | `test_generators` 39 IDs, `test_coroutines` 56, `test_asyncgen` times out |
| Type parameters, annotations | L | Partial | `test_type_params` 82 IDs, `test_annotationlib` 57 |
| Classes, descriptors | L | Partial | `test_descr` and `test_super` end by signal. `len(MagicMock())` ignores the configured value |
| Imports, modules | L | Partial | Corpus and part of the importlib suite pass |
| Deep recursion | L | Mostly | `RecursionError` at run time (`pon-runtime/src/stack_guard.rs`); source nesting still aborts |

### Types and operators

| Area | Class | Status | Evidence and known gaps |
|---|---|---|---|
| `int`, `bool` | L | Good | Corpus, proptest, Hypothesis. `test_bool`, `test_pow` pass; `test_int` 9 IDs. Large exponents and shift counts raise `ValueError` where the result is small |
| `float`, `complex` | L | Partial | Hypothesis; `float` subclasses now keep their value (#42). `test_float` 13 IDs, `test_complex` 15 |
| `str`, `bytes`, `bytearray` | L | Partial | `test_str` times out, `test_bytes` stops at import. `bytearray([1, 2, 3])` raises `TypeError` |
| `list`, `tuple`, `dict`, `set` | L | Partial | Corpus, proptest, Hypothesis. `test_list` 16 IDs, `test_tuple` 12; `test_dict` ends by signal; `test_set` times out |
| `memoryview`, buffers, `array` | L/C | Weak | `test_memoryview` 106 IDs, `test_buffer` 94, `test_array` 475. `array * int` and `array + array` raise `TypeError` |
| Operator dispatch and subclasses | L | Partial | Hypothesis tests `test_operator_methods` and `test_number_methods` pass. `test_binop` 2 IDs, `test_operator` 27 |

### Library, runtime, platforms

| Area | Class | Status | Evidence and known gaps |
|---|---|---|---|
| Standard library | L/C | Subset | Vendored `Lib` plus Rust modules in `pon-runtime/src/native/`. Only the floor files say what holds |
| `ctypes` | L/C | **Broken on Linux** | `import ctypes` fails: `dlopen` returns an error (section 7) |
| `threading`, `asyncio`, `subprocess` | L/C | Weak | `test_threading` times out, `test_subprocess` ends by signal. `RLock.acquire` ignores its arguments. One stress script |
| Finalizer and weak-reference timing | I | Intentional difference | Tracing collector ([ADR 0003](../adr/0003-no-gil-gc-coordination.md)). Not covered: a weak reference that returns a half-dead object, which is a memory defect |
| Reference counts, `sys.getrefcount` | C | Not provided | No count in the header; the function is absent (M) |
| Global lock | C | Absent by design | `sys._is_gil_enabled()` is false (M). Pon does not promise that shared-state operations are atomic (`docs/contracts/gc-threading.md`) |
| `sys.getsizeof` | C | Intentional difference | `pon-runtime/src/native/sys.rs`, comment at `sys.getsizeof` |
| Bytecode, `dis`, `sys.settrace` | C | Out of scope | `pon-conformance/exclusions.toml`. `sys.monitoring` exists but lacks `use_tool_id` and `register_callback` (M), which misleads callers |
| Subinterpreters | L/C | Out of scope today | Excluded as internals, although PEP 734 made them a public module; needs an explicit decision |
| Extensions rebuilt from source | A | Experimental subset | Section 7 |
| CPython `.so` files, `abi3` wheels | B | Unsupported | Section 7 |
| AoT without dynamic code | P | Supported | 233 programs in the AoT floor |
| `eval`, `exec` in AoT | P | Opt-in | `--allow-dynamic`; harness unit tests only, no floor |
| Optimizing compiler | P | Experimental, off | `PON_OPTIMIZE=1`; rebuilt in `d134c56` |
| Linux x86-64 | P | Main platform | All floors |
| macOS arm64 | P | Barely tested | Two tests; the job was cancelled in the run above |
| macOS x86-64, Linux arm64, Windows | P | No CI run | macOS x86-64 has a selector-table check only |

## 4. Test classification

### State of the CPython suite

| Status | Modules (M) | Detail |
|---|---:|---|
| pass | 95 | 79 with a successful test, 16 empty or skipped only. The floor drops the 16 (`retain_floor_evidence`, `full.rs`) |
| fail | 419 | 282 other outcomes, 92 incomplete output (16 of them by signal), 45 timeouts |
| semantics-divergent | 0 | The ledger is empty |
| excluded | 125 | 102 C ABI, 21 interpreter internals, 2 platform; 23 patterns |
| unsupported | 110 | All on the **reference** side: 55 `SkipTest`, 20 `TypeError` in the driver, 14 without a display, 7 timeouts, 14 other |

`conformance-full-floor.json` protects 34 of the 79. All 34 pass. 65 modules
fail by three test IDs or fewer; they are the cheapest next candidates.
`test_math` and `test_decimal` pass without a single successful test, so they
prove nothing.

### Rules

| Class | Rule | Recorded in | Effect on CI |
|---|---|---|---|
| Passing | Equal results **and** at least one successful test | Floor file | Loss of a listed item fails |
| Known unsupported | A feature Pon does not offer, with the error it raises | `exclusions.toml`, or a listed reason | Counted, never as a pass |
| Intentional difference | Class C or I, with CPython's and Pon's behaviour written down | `divergence-ledger.toml`, per test ID | Counted, never as a pass |
| Unexpected failure | Everything else | Scoreboard | Fails if it was on the floor |
| Flaky | Another result for the same commit, input and mode in three runs | Ledger with issue and end date | Off the floor until fixed; no automatic retry to green |
| Platform exclusion | Cannot apply on that platform | `exclusions.toml`, `platform-inapplicable` | Counted per platform |

A timeout is "unexpected failure", not "hang": the suites run debug builds. A
signal or a Rust panic is always a defect. Every skip needs a reason, and a
missing reason is an unexpected failure.

### What must change to follow the rules

| Today (S) | Change |
|---|---|
| 22 of 263 programs in `pon-conformance/corpus/cpython/` are not in `MANIFEST`; nothing warns | List the 17 that pass now and the other 5 with their fixes. Fail on an unlisted file, checked in `cpython_manifest_modules` (`suite.rs`) |
| 45 passing suite modules are unprotected | Add those that also pass in a second run |
| `marshal_function_code_shell.py` is listed but not on the JIT floor, though the contract uses it to justify a skip | Add it |
| The driver replaces each skip reason by `skip` or `skip-cpython-only` (`full.rs`) | Keep the reason in the scoreboard |
| Tests marked `cpython_only` skip on Pon, so their module cannot pass. One test ID is hard-coded as an exception (`is_documented_cpython_only_skip`). It is the first difference in 15 of the 282 modules (M) | Add the ledger reason `cpython-only`, per test ID; remove the hard-coded one |
| Any failure whose stderr contains "unsupported" counts as `unsupported` (`is_unsupported_pon_output`, `suite.rs`). Python's own `TypeError: unsupported operand type(s)` matches | Match the exact prefix of Pon's own message |
| `test_ctypes*` is excluded because Pon has no foreign-call interface, but a `_ctypes` module exists (`native/big_cext.rs`) | Correct the note and add one smoke test |
| Ledger entries need approval by an undefined "orchestrator" | A reviewer who is not the author of the change |

A floor per test ID would show partial losses inside failing modules. It needs
stable IDs and more upkeep. Defer until the reasons above are stored.

Test runners: `cargo test` and the conformance harness stay. `cargo-nextest`
found no defect and cost the same CPU time (517 against 501 s, M); defer it.
`rstest` and `pytest` solve no problem seen here (E); reject both.

## 5. Differential testing against CPython

### What exists

| Input | Compared | Cost | Verdict |
|---|---|---|---|
| Corpus, 245 programs | stdout, stderr, exit status, byte-exact | 156-184 CPU s (release, M) | Keep, complete the list |
| Hypothesis, 13 tests, 200 programs each (`scripts/properties/test_against_cpython.py`) | `repr` of the result after each step, exception type | 224 CPU s (M) | Keep, add new random programs |
| CPython suite, 749 modules | Outcome per test ID | 4 CI jobs, 41 to 64 min each in the run above | Keep |
| Template fuzzer (`pon-conformance/src/fuzz.rs`), 10 templates | stdout, exception class, exit status | 5.7 CPU s with CI's 50 programs, build not counted (M) | **Remove** |

Why the fuzzer goes: its step returns success when programs differ
(`SuiteName::Fuzz` in `pon-conformance/src/main.rs`). With a deliberately wrong
Pon, 11 of 20 programs differed and the exit status was 0 (M). It found none of
12 planted defects and no difference in 2,700 programs. Hypothesis found two of
the 12 with CI's programs and a third with new random ones. The planted defects were
chosen by hand, so this is not a detection rate. `README.md`,
`docs/contracts/conformance.md`, `scripts/gate.sh` and the workflow mention the
suite and must change with it; accepted ADR 0004 names it too.

The 22 unlisted programs are the best value found: 5 fail and show five real
defects (`lang_with_suppression_order`, `lang_exception_cleanup`,
`lang_walrus_ternary_scope`, `lang_unpack_iterator_errors`, `mock_basics`; M).

### The oracle

| Observable | Rule |
|---|---|
| Value and its type, stdout, object state after each step, order of side effects | Exact |
| Exception type; types of `__cause__` and `__context__` | Exact. Hypothesis does not check the chain yet; a planted defect there was missed (M) |
| Exception message | Exact in the corpus. In generated programs do not compare |
| Floats | Exact `repr`; no tolerance |
| Set order, hash of `str` | `PYTHONHASHSEED=0` in the corpus; sort in generated programs |
| Time, time zone | `TZ=UTC`; never print a clock value |
| `id()`, addresses in `repr`, `getsizeof`, reference counts | Do not generate |
| `__del__`, weak-reference callbacks | Only after `gc.collect()`, and compare the set of events, not the order |
| Paths, platform values | Replace by a fixed word before comparing |
| Timeout or crash of Pon only | A failure. Hypothesis reports `hung` or `crashed` |
| Timeout, crash or `SkipTest` of CPython | No verdict; count as a generator or harness defect |

AoT executables run with a cleared environment, without `TZ` or
`PYTHONHASHSEED` (`run_executable_with_ponpath`, `pon-conformance/src/aot.rs`).
Set both, so that they run under the same conditions as the reference.

### From a difference to a record

| Verdict | Then |
|---|---|
| Confirmed defect | Shrink, fix, add the small program as a **new** corpus file |
| Intentional difference | Ledger entry; the generator avoids it |
| Unsupported | Exclusion with reason; the generator avoids it |
| Implementation-dependent | Add a normalization rule above |
| Generator defect | Fix the test |
| Reference ambiguity | Decide once, write it in the ledger |
| Needs investigation | Stays a failure. No quiet state |

**Shrinking.** Hypothesis reduced the set defects to 1-3 operations in 6-26 CPU s
(M). A grammar-aware reducer would help only with long real files; defer it.

### Additions

| Change | Where | Tier |
|---|---|---|
| List the corpus files, fail on unlisted ones | `MANIFEST`, `suite.rs` | pull request |
| Corpus with `PON_GC_STRESS=100 PON_GC_POISON=1` and `--check-floor`. No new code, 130 CPU s with a release binary (a plain debug floor run costs 231). It finds a real use after free (`pickle_buffer`), so it is red until that is fixed | `scripts/gate.sh` | pull request |
| Hypothesis without the `CI` variable, time-limited, seed printed. CI now repeats the same programs, and so missed a planted defect that three other seeds found | scheduled job | nightly |
| Generated `__eq__` that changes its container; nested `raise` in `except` and `finally` | `test_against_cpython.py` | pull request |
| Corpus with GC stress period 10 | scheduled job | nightly |

**Metamorphic checks** are useful where CPython cannot judge. Only two earn a
place: the same program with and without forced collection, and the same program
in each mode. Both reuse the corpus. Algebraic rewrites are not valid for Python
objects in general, and nothing measured asks for them; reject.

## 6. Equivalence of the execution modes

The request for an interpreter comparison does not apply. The comparison is
CPython, baseline, optimizer and AoT. All three Pon modes share the IR and the
runtime helpers, so an error there is the same in each mode. **Mode comparison
therefore never replaces CPython.**

| Mode | How to force it | In CI |
|---|---|---|
| Baseline | Default; `PON_TIER0_ONLY=1` | JIT floor, 244 programs |
| Optimizer, background | `PON_OPTIMIZE=1` | 3 programs in `pon/tests/run_cli.rs` |
| Optimizer, synchronous | plus `PON_SYNC_TIERUP=1` | 4 programs in `run_cli.rs` |
| AoT | `pon build` | AoT floor, 233 programs |
| AoT with dynamic code | `--allow-dynamic` | Harness unit tests |
| AoT with inline paths | `--opt` and `PON_OPTIMIZE=1` | None |

The `tier0diff` step in `scripts/gate.sh` repeats the floor, because the
optimizer is off anyway (`process_driver`, `pon-jit/src/tierup.rs`). Remove it,
or turn it into the optimizer run below.

**Measured on 267 programs**, 245 listed and 22 unlisted (stdout, stderr and exit status):

| Mode | Differs from CPython | Differs from baseline |
|---|---:|---:|
| Baseline, twice | 5 | 0 |
| Optimizer, synchronous or background | 5 | 0 |
| Optimizer, thresholds at 1 (patched build) | 5 | 0 |
| GC stress 100 and poison | 6 | 1 |
| AoT, 30 programs | 0 | 0 |

The five are the unlisted programs of section 5; none is an AoT sample. The
sixth is `pickle_buffer`.

This is weaker evidence for the optimizer than it looks. A function is
considered after 16 calls or 10,000 loop turns
(`docs/contracts/jit-tiering.md`), so only 59 of the 267 programs reach it. A
planted optimizer defect passed the corpus in every mode. An existing `run_cli`
test found it. Hypothesis found it in 3 of 4 runs with thresholds at 1, and in 0
of 2 without (M).

| Decision | When |
|---|---|
| Keep the JIT and AoT floors separate | Now |
| Keep `inline_int_operators_agree_with_the_runtime` and its neighbours; every new inline path extends them | Now |
| Threshold switch (28 lines, about 10 of them logging), then corpus and Hypothesis with the optimizer | Before the optimizer becomes the default, not earlier |
| Run `--opt` on a sample of the AoT floor | Same moment |
| Compare each program in all modes on every pull request | Reject: no difference found, and AoT costs a link per program |

A failing case is one Python file plus the environment variables above. Record
both, with the commit and target, and add the file to the corpus.

## 7. Native interoperability

Pon has three native surfaces: C extensions rebuilt against
`pon-runtime/include/Python.h`, a small `ctypes`, and bundled C libraries. An
equal-looking `PyObject` struct proves nothing: Pon's header is `ob_type` and
`gc_meta`, without a count.

### Contract and state (S unless marked)

| Interface | Contract | Gap |
|---|---|---|
| CPython binary, stable ABI | Refused. Wheels with `.so`, `.pyd` or `.dylib` members are rejected (`pon/src/wheel/compat.rs`) | The loader still looks for `.cpython-314-*` and `.abi3.so` names and calls `dlopen` before it checks for `PyPon_SetCapi` (`extension_suffixes`, `pon-runtime/src/capi/mod.rs`) |
| Layout | The bootstrap compares `sizeof(PyPonCapi)` (`pon-runtime/capi/pon_capi_bootstrap.c`) | Covers the table of tables only. A change inside one family table is not seen. The `sizeof`/`offsetof` probe that `capi.md` asks for was not found |
| Calling convention | `ml_flags` selects the C signature | Wrong flags are undefined behaviour, as in CPython |
| Owned references | `Py_INCREF` pins the object for the collector; `Py_REFCNT` is always 2 | None found |
| Borrowed references | Safe only while visible on a scanned C stack | Stored in a global without `Py_INCREF`, they can dangle |
| Small integers | Tagged words reach C code unchanged (`cfunction_call`, `foreignize_type_result`) | API calls handle them; a direct struct read does not. `capi.md` does not say so |
| Errors | `NULL` or `-1` plus the thread's exception | Covered by a test |
| Member access | Offset into the instance | `member_descr_get` (`capi/typeobj.rs`) does not check the instance type, so a wrong object is read at that offset |
| Threads | `PyGILState_*` and `PyEval_SaveThread` give no exclusion | A long C call can delay every collection. Not reproduced |
| Cleanup | Handles of loaded modules are kept | After a failed `PyInit_*` the loader calls `dlclose`, although the library's types were registered. Not reproduced |
| `ctypes` | Up to 6 integer or pointer arguments (`cfunc_call`, `native/big_cext.rs`) | `import ctypes` fails, see below |

**`import ctypes` fails on Linux (M, 3 of 3 runs, release build of
`f567611`).** The library calls `dlopen` with mode 0 to load the main program.
Pon passes 0 on (`ctypes_dlopen_entry`), and Linux needs `RTLD_NOW` or
`RTLD_LAZY`. `_ctypes.dlopen(None, 0)` fails and mode 2 works; CPython accepts 0.
The exclusion of `test_ctypes*` hid this. Callbacks and `double` arguments were
not tested, because the import fails first.

### Tests

The `capi` modules hold 26 Rust tests; most compile a small C extension and load
it. They cover argument parsing, containers, numbers, strings, types, pins,
buffers, multi-phase init and tracing. No test was found for several threads, a
failed init, a rejected handshake or a real package.

| Action | Decision |
|---|---|
| Keep the 26 tests | Retain |
| Type check in `member_descr_get`, with a test that passes a foreign object | Adopt. It also limits the damage of the inline-cache defect that pairs two types |
| `RTLD_NOW` in both `ctypes` open paths, with an `import ctypes` test in `run_cli.rs` | Adopt; add to the small runtime fixes |
| One C probe that prints sizes and offsets, compared with Rust | Do it with the next change to a table or struct |
| `dlclose`, thread and handshake tests | When a defect or a package needs them |
| State in `capi.md` that arguments may be tagged words | Adopt; one sentence |
| Test a real extension package | Defer. The first should be one small pure-C module, after the points above. NumPy is too large to locate a failure |
| Tests with CPython binaries | Reject: outside the contract |

## 8. OMP2 boundary

**Decision: no OMP2-specific change to Pon.** No OMP2 source was available to
this study, so this rests on Pon's side only. Pon's documents describe OMP2 as a
consumer that chooses a runtime and owns a CPython worker (ADR 0001).

| Case | Owner | Decision |
|---|---|---|
| Verify Pon itself | Pon: `scripts/gate.sh` and CI | Must run without OMP2 |
| Verify programs that run on Pon | The program's owner, with tools on CPython | A pass on CPython is no proof for Pon, nor the reverse |
| Small deterministic helpers on Pon | OMP2 may call `pon FILE` | Possible, not advised yet: `json` and `dataclasses` take 7 to 8 CPU s to import (M), and `pon run FILE` returns 1 for `sys.exit(7)` and even for `sys.exit()` (M) |
| Hypothesis, Z3 or similar on Pon | Nobody | Reject, see below |
| Orchestration | OMP2 | Calls a command, reads the exit status. Pon knows nothing of it |

**Hypothesis drives Pon; it does not run on Pon.** Version 6.179.0 needs a
CPython binary module, and its import failed on an earlier build. The older
pure-Python 6.150.0 stopped at `array * int`, then at `bytearray` from integers.
Both still raise `TypeError` on `f567611` (M). `ctypes`, which the Z3 bindings
need, cannot be imported. A verifier on an unproven runtime could also hide the
defect it looks for.

`bytearray([1, 2, 3])`, `array` operators, `import ctypes`, import time and the
exit status are worth fixing for ordinary users, whatever happens to
verification. `sys.settrace` and CPython binary modules are not justified by
this topic. No verifier or fuzzer belongs in the production runtime.

## 9. Not established

- Nothing here was measured on macOS or arm64.
- The CPython suite ran only as a debug build; how many timeouts vanish in a
  release build is not measured.
- Suite causes come from shortened messages, not from reproductions.
- Whether the 45 unprotected modules are stable at this commit: one run only.
- 237 programs were not compared in AoT mode in these measurements; the AoT
  floor in CI covers 233 programs by itself.

Scripts, patches and reproductions belong in `docs/verification/evidence/`.
