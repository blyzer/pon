# Architecture and verification baseline

What exists today: engines, pipeline, checks, invariants, unsafe code, native
boundary and defects. This is an assessment, not a contract; the binding texts
are under [contracts](../contracts/). Commit `f567611`, Linux x86-64.

Labels: **M** measured, **S** read in source, **E** estimated or judged. `B1` to
`B24` are the open defects of section 8; `D01` to `D12` are the *planted* defects
of the [experiments](experiments.md).
Pull request 44 (head `41e4336`, contains pull request 43) is open; "fixed by
43" or "fixed by 44" means fixed there, not on `f567611`.

## 1. Summary

| Question | Answer |
|---|---|
| Engines | A baseline compiler, an optimizing compiler (off by default) and ahead-of-time (AoT) builds. **There is no interpreter and no bytecode** (S, [ADR 0002](../adr/0002-shared-ir-native-execution.md)) |
| Where the risk is | In `pon-runtime`: 224,408 of about 275,000 lines, and 10,943 of 11,010 unsafe blocks outside tests (M). Generated code mostly calls its helpers |
| Dominant defect family | An object that the collector cannot see: 10 of 51 historical defects (section 7) |
| Memory-safety defects open on `f567611` | Young-holder use after free, weak reference in `__del__` (crash of the first and all of the second fixed by 44), freed `__module__` strings, mixed inline cache (possible through C members). Two more read in source: `dlclose` after a failed load, unscanned C threads |
| Best existing checks | `cargo test` with property tests, the 245-program CPython corpus, Hypothesis against CPython |
| Main holes in the checks | GC stress is not in CI, the fuzz step cannot fail, 22 corpus programs run in no suite, the Loom models check copies |

## 2. Architecture

### 2.1 Pipeline and owners (S)

| Step | Owner | Where |
|---|---|---|
| Lexing, parsing, Python AST | Upstream: Ruff 0.14.0 (git tag) | Called only by `parse_module_source`, `pon-ir/src/parse.rs`, with Python 3.14 |
| Name mangling, scopes, annotations | Pon | `pon-ir/src/lower/mangle.rs`, `scope.rs`, `synth.rs` |
| AST to PON IR | Pon | `pon-ir/src/lower.rs` and `lower/` |
| Desugaring pass | Pon; returns its input unchanged | `desugar_module`, `pon-ir/src/desugar.rs` |
| IR to Cranelift IR | Pon | `pon-codegen/src/baseline.rs` and `baseline/` |
| Inline paths for small ints | Pon; optimizing tier only | `pon-codegen/src/baseline/small_int.rs`, `can_optimize` in `optimizing.rs` |
| Optimization, instruction selection, register allocation, encoding | Upstream: Cranelift, pinned `=0.133.1` | `Cargo.toml` |
| JIT memory, object files, relocation | Upstream: `cranelift-jit`, `cranelift-object`; Pon chooses flags | `pon-codegen/src/isa.rs`, `pon-aot/src/isa.rs` |
| Linking | System linker | `pon-aot/src/link.rs` |
| Python semantics, object model, modules | Pon | `pon-runtime/src/` |
| Collector | Pon | `pon-gc/src/lib.rs`, `handshake.rs` |

There is no optimization pass on the PON IR and no IR verifier. Cranelift's own
IR verifier is on by default and Pon does not turn it off; its register-allocation
checker is off.

### 2.2 Runtime parts (S)

| Part | How it works | Where |
|---|---|---|
| Values | Pointer-sized. Low bit 1: a 63-bit immediate int. Low bits 00: heap pointer or NULL | `pon-runtime/src/tag.rs`, [contract](../contracts/value-representation.md) |
| Object header | `ob_type` and `gc_meta`. No reference count | `pon-runtime/src/object.rs` |
| Type objects | Never freed | `sync.rs`, `namespaced_types` |
| Calls | `pon_call` to an entry address in the function object | `abi.rs`; the entry cast is a `transmute` to `PyCodeFn` |
| Exceptions | A helper returns NULL (or -1) and sets the thread's pending exception; generated code tests and jumps to the handler | `abi/exc.rs`, `thread_state.rs` |
| Imports | Each source module is compiled by its own `JitEngine`, which is leaked on success so that code stays valid | `load_source_module`, `pon/src/run.rs` |
| Collector | Stop-the-world, non-moving, full mark and sweep. Objects up to 1 KiB live in 64 KiB spans. New objects are kept for one cycle ("young"). Concurrent marking exists as code but no production path starts it | `Heap::collect`, `begin_concurrent_marking` |
| Collection trigger | New allocation reaches the larger of 64 MiB and the bytes last found reachable | `auto_collection_due`, `abi.rs` |
| Roots | About 20 families listed by hand; precise stack maps for baseline JIT frames; word-by-word scan for all other frames and all other threads | `collect_impl`, `push_registered_thread_roots`, `scan_stack_mixed` |
| Threads | No GIL; Python threads run in parallel. Collections stop them at safepoints, with no time limit | `sync.rs`, `wait_for_registered_threads_to_stop`, [ADR 0003](../adr/0003-no-gil-gc-coordination.md) |
| Object locks | 4,096 striped mutexes, chosen by address | `sync.rs`, `begin_critical_section` |
| Attribute and global caches | One cell per call site, shared by all threads, read without a lock | `pon-runtime/src/feedback.rs`, `FeedbackCell` |
| Signals | The handler sets a bit and a flag; the main thread acts on them at safepoints | `native/signal.rs` |

The statement on stack maps in `README.md` and the
[GC contract](../contracts/gc-threading.md) agrees with the code at `f567611`.

## 3. Execution paths (S unless marked)

| Path | Status | Facts |
|---|---|---|
| Interpreter, bytecode | **Does not exist** | - |
| Baseline JIT (tier 0) | **Implemented, default** for files, `-c`, `-m`, the prompt, `eval`, `exec` and imports | `pon-jit/src/lib.rs`, `OptLevel::None` |
| Optimizing JIT (tier 1) | **Experimental**, only with `PON_OPTIMIZE` set and not `0` | Same lowering as the baseline plus inline int paths that fall back to the helper. Starts after 16 calls or 10,000 loop rounds (`abi.rs`). Generators stay on the baseline. `OptLevel::Speed` |
| Entry into a running loop (OSR) | **Experimental**, with tier 1 only | Tier 1 code entered at the loop header; locals and live values together at most 16 (`OSR_MAX_LIVE`) |
| Return from tier 1 to tier 0 | **Not used**; only the accounting remains | [Tiering contract](../contracts/jit-tiering.md) |
| Static AoT | **Implemented**, own floor of 233 programs | No JIT inside, so no `eval`, `exec` or later source imports |
| AoT with `--allow-dynamic` | **Implemented**, a mix: adds the JIT for dynamic code | `pon-aot-dynamic/src/lib.rs` |
| AoT with `--opt` | **Experimental**; also needs `PON_OPTIMIZE=1` | `pon-aot/src/lib.rs` |
| C extensions rebuilt from source | **Implemented**, partial API | [C API contract](../contracts/capi.md) |
| CPython binary extensions | **Unsupported on purpose** | [ADR 0001](../adr/0001-extension-compatibility-tiers.md) |

Consequences:

- All engines share the parser, the lowering and the runtime. Agreement between
  them says nothing about faults in those parts; only CPython can show them.
- The engines differ in root finding (precise maps for the baseline JIT only),
  inline paths, code placement and linking. That is what a comparison between
  them tests.
- `PON_TIER0_ONLY` turns tier 1 off and wins over `PON_OPTIMIZE`.
  `PON_SYNC_TIERUP` compiles in the calling thread. There is no switch for the
  thresholds or for the caches.
- On the 267 corpus programs, tier 1 gave no difference from the baseline, but
  only 59 programs reached it (M).

## 4. Existing verification

### 4.1 Tools and suites

| Check | Covers | Runs in | Limit |
|---|---|---|---|
| `cargo test`, 723 `#[test]` attributes in the source (M) | Units, and 52 command-line tests in `pon/tests/run_cli.rs` | Fast gate | Six of twelve planted defects found (M; a chosen sample, not a rate) |
| proptest: 1 property in `pon-gc/src/properties.rs`, 6 in `pon-runtime/src/properties.rs`, 2 in `native/marshal.rs` | Object graphs, dict, set, slices, ints, `marshal` | Fast gate, seed 42 | No finalizers, weak references, user `__eq__`, or int against float |
| CPython corpus: 245 listed programs | Output and exit status against CPython 3.14 | Fast gate, floor 244 | 22 programs in the folder are not listed and never run |
| AoT parity | The same programs built ahead of time | Fast gate, floor 233 | Static AoT without `--opt` |
| CPython's own suite | Whole modules | CI, four shards | 34 modules protected |
| Hypothesis, 13 tests, `scripts/properties/test_against_cpython.py` | Random programs against CPython | CI | The same 200 programs per test every time |
| Fuzz suite, `pon-conformance/src/fuzz.rs` | Ten templates with random numbers | CI | **Always ends with status 0**, also when 11 of 20 programs differ (M). It clears the environment, so `PON_GC_STRESS` and `PON_OPTIMIZE` do not arrive |
| Loom, 2 models | Mark barrier, two-lock order | Fast gate | Both check **copies** of the logic (`pon-gc/tests/loom_barrier.rs`, `pon-runtime/tests/loom_mutex.rs`); the first models a mode that is never on |
| `tag_discipline.rs` | Text check: public `pon_*` helpers with object parameters untag first | Fast gate | 140 functions; about 850 other `extern "C"` functions with object parameters are outside it (M) |
| `ft-stress` | Four threads and one counter | Fast gate | One script |
| `PON_GC_STRESS`, `PON_GC_POISON`, `scripts/gc-stress/run.sh` (54 cases) | Missing roots | **Not in CI**; a few command-line tests set the variables | Poison covers small slots only, not large blocks or freed buffers |
| Bench, 7 kernels | Tier 1 against tier 0, and CPython | `gate.sh full` only | Not in CI |
| Clippy | `undocumented_unsafe_blocks = "warn"` in `Cargo.toml` | **Never run** by the gate or CI | - |
| macOS | 2 command-line tests; a type check of system constants for other Unix targets | CI | arm64 code generation is barely compared |

"Fast gate" is `scripts/gate.sh fast`; CI is
`.github/workflows/conformance.yml`. Not found in manifests, scripts or CI:
Miri, any sanitizer, Valgrind, Kani, Shuttle, cargo-fuzz, cargo-mutants,
cargo-deny, cargo-audit, CodeQL.

### 4.2 Diagnostics

`PON_GC_STATS` (object census), the `alloc-stats` feature (malloc by size and
site), `PON_GC_TRACE_ROOTS`, and `pon.tier`, `pon.state`, `pon.ir`, `pon.clif`,
`pon.asm` for one function. See [GC diagnostics](../gc-diagnostics.md).
Collection pause time is not reported.

## 5. Runtime invariants

"None" means that no check aims at the invariant. **Broken** means a known case
violates it on `f567611`; the number points to section 8.

### 5.1 Objects and values

| Id | Invariant | Relied on in | Covered by | Gap |
|---|---|---|---|---|
| O1 | Low bits tell ints from pointers; ints are 63 bits | `tag.rs` | Unit tests, property `small_integers_survive_tagging` | Small |
| O2 | A function that takes objects untags them before reading a field | All `pon_*`, `capi/`, `native/` functions | `tag_discipline.rs` for 140 helpers | Medium: the rest is habit |
| O3 | The header comes first and related layouts share a prefix | Casts such as `types/dict.rs`, `dict_storage_ptr` | Compile-time asserts in the same files | Small where asserted |
| O4 | The GC type id fits the block's real layout | Trace and finalize callbacks | `gcstats.rs` compares names and ids only | Medium |
| O5 | Type objects never die | `sync.rs`; type addresses in caches | None | Small while types leak |
| O6 | What a leaked box holds is reported as a root | `Box::into_raw` types with a namespace | GC stress, not in CI | **Broken**: B3 |

### 5.2 Collections

| Id | Invariant | Relied on in | Covered by | Gap |
|---|---|---|---|---|
| K1 | Each entry has one bucket; bucket index < entry count; at least one bucket is free | `types/dict.rs` `find_entry_index`, `types/set_.rs` `find_set_index` | Indirectly: `dicts_match_a_list_of_pairs`, `sets_match_a_list_of_elements` | Medium: no direct check of the table |
| K2 | Order, length, first key wins, collisions | Language rules | The same properties, Hypothesis | Small |
| K3 | A lookup stays correct if a user `__eq__` changes the container | `version` and restart in `find_entry_index` | Fixed cases in `run_cli.rs` | Medium: planted defect D06 passed all existing checks (M) |
| K4 | List length <= capacity and all slots up to length are set | `types/list.rs` | `list_slices_match_the_language_reference` checks values only | Medium |
| K5 | An iterator notices a change of size | `abi/map.rs` `pon_dict_iter_next` | None for dict | **Broken** for dict: B12. Sets raise as in CPython (M) |
| K6 | State is read again after object locks were given up | `sync.rs` `release_critical_sections` | Threaded scripts in `run_cli.rs` | Medium: depends on timing |

### 5.3 Garbage collection

| Id | Invariant | Relied on in | Covered by | Gap |
|---|---|---|---|---|
| G1 | A reachable object survives unchanged | Everything | Property `collections_keep_exactly_what_is_reachable` | Small in `pon-gc` |
| G2 | Every holder outside the heap is in the root list | `collect_impl` | GC stress cases, not in CI | **Large**: planted defect D08 passed `cargo test`, the corpus and all 54 stress cases run at periods 0 and 10 (M) |
| G3 | Each trace callback reports every reference | 63 `GcTypeInfo` literals, 58 `HeldRoots` implementations (M) | Case by case | **Large** |
| G4 | After a finalizer ran, tracing the block is safe | `Heap::collect`: the block is freed one cycle later | None | **Broken**: B1 |
| G5 | What a retained young object refers to is still valid | Young bits in `sweep` | None | **Broken**: B1. 44 removes the crash (empty tables), but a young object without user code is still kept and not traced |
| G6 | User code never sees a finalized object | `CodeFinalizer` | Strong references only: `user_code_runs_before_anything_it_reaches_is_finalized` | **Broken**: B2 |
| G7 | A finalizer runs at most once | Finalized bits | Unit tests in `pon-gc` | Small |
| G8 | Dead old objects are freed, cycles included | Memory bound | The property; unit tests | Small. Weak references are the exception: B11 |
| G9 | Live, new and reachable byte counts are right | Collection trigger | One unit test each | Medium: planted defect D03 passed (M) |
| G10 | Allocation bits, live counts and the span index agree after a sweep | Allocator | Indirect | Medium |
| G11 | No thread changes objects while marking runs | `GcHandshake`, `enter_blocking_region` | Unit tests of the phases; threaded scripts | Medium: planted defect D04 passed the fast-gate suites (M) |
| G12 | Every attached thread reaches a safepoint | Collector waits without limit | `nogil_clif_polls_function_entry_and_loop_backedge` for generated code | Medium: native code that blocks without `sync::blocking` stalls all (B22) |

### 5.4 Execution

| Id | Invariant | Relied on in | Covered by | Gap |
|---|---|---|---|---|
| E1 | NULL result if and only if an exception is pending | NULL tests in generated code | NULL without an exception is caught at run time for calls (`abi.rs`), not the reverse; `returned()` in `properties.rs` | Medium for other helpers |
| E2 | A value that lives across a call is in a stack map or a spill slot | `stackmap.rs`, `baseline/spill.rs` | Corpus `gc_expr_temps`, `gc_frame_window` | **Large**: `stackmap.rs` has no unit test |
| E3 | Native frames keep their frame pointer | `scan_stack_mixed` | None; set in `.cargo/config.toml`. A job that sets `RUSTFLAGS` drops it | Medium |
| E4 | Tier 0, tier 1 and AoT give the same results | Tier-up, AoT | `run_cli.rs` runs hot programs with and without tier 1; AoT floor | Medium: tier 1 is not in the floor runs |
| E5 | A Rust panic does not cross into generated or C code | `catch_object_helper`, `catch_status_helper` | None; the [ABI contract](../contracts/runtime-abi.md) asks for a test. An uncaught one aborts the process | Medium |
| E6 | A cache record belongs to one type | `FeedbackCell::ic_snapshot` | None | **Broken**: B4 |
| E7 | A set signal bit implies a set flag | `mark_signal_pending`, `take_pending_words` | None | Fails in a model only: B21 |
| E8 | `__exit__` runs for each manager that was entered | `lower_with_stmt` | An unlisted corpus program | **Broken**: B5 |

### 5.5 Native interoperability

| Id | Invariant | Relied on in | Covered by | Gap |
|---|---|---|---|---|
| N1 | An object is a root until C releases its last reference | `CAPI_PINS`, `capi/mod.rs` | C test `c_api_new_refs_survive_collect_and_decref_unpins` | Small for new references; borrowed ones are protected only while on a scanned stack |
| N2 | `tp_traverse` or declared members report what C holds | `capi/typeobj.rs` | `gc_tracked_c_type_traverse_roots_payload` | Medium: depends on the extension |
| N3 | Library code stays mapped while its types are registered | `load_extension_module` | None | **Large**: B23 |
| N4 | Rust and C agree on struct and table layouts | `include/pon_capi/*.h` | Load check of the size of the nine-word hub; `_Static_assert` for traceback, frame and StopIteration | **Large**: a change inside a table is not noticed |
| N5 | A C member is read only from an object of its type | `member_descr_get`, `capi/typeobj.rs` | None | **Large**: no type check there; B4 could supply a wrong object |
| N6 | The declared parameters of a helper equal the Rust function | `HELPERS`, `abi.rs` | None in the repository. A one-off script compared all 173 rows: count and width agree (M) | Medium: nothing keeps it so |

## 6. Unsafe code and native boundary

**Limit of this inventory.** It describes unsafe code by category and names the
most dangerous functions. It does not list each block: there are about 11,000,
most repeat one pattern. Counts show where to look; they are not a safety score.

### 6.1 Counts (M)

Script: `evidence/baseline/unsafe_count.py`. Tests, comments and strings are left
out. "Documented" means a SAFETY comment within about six lines.

| Crate | Unsafe blocks | Documented | Used for |
|---|---:|---:|---|
| `pon-runtime` | 10,943 | 2,376 (22%) | Object access, helper calls, libc, C API |
| `pon-gc` | 25 | 19 | Spans, tracing, stack scan |
| `pon-jit` | 22 | 6 | Entry casts, tier-up pointers |
| `pon` | 12 | 0 | Process entry |
| `pon-conformance` | 7 | 7 | Test harness |
| `pon-aot-dynamic` | 1 | 1 | Hook installation |
| `pon-ir`, `pon-codegen`, `pon-aot`, `pon-abi` | 0 | - | Their output is unchecked machine code |

`pon-runtime` also defines 1,050 `unsafe fn` and 2,648 `unsafe extern "C" fn`;
71 of them have a SAFETY comment.

| Area of `pon-runtime/src` | Blocks | Documented |
|---|---:|---:|
| `native/` (standard library) | 5,113 | 1,592 |
| `types/` | 1,842 | 166 |
| `abi.rs`, `abi/` | 1,698 | 225 |
| `capi/` | 1,268 | 215 |
| Other files | 1,022 | 178 |

### 6.2 Categories

Found by text patterns; a block can be in several. 4,082 blocks matched none.
Nearly all rows need the same three facts, which no type expresses: the pointer
is **live** (rooted), **untagged**, and **of the expected type**.

| Category | Blocks | Caller must guarantee | Ownership and lifetime | Alignment | Threads | Tests today | Better check |
|---|---:|---|---|---|---|---|---|
| Call to another Pon unsafe function | 4,323 | Live, untagged objects | Collector owns; caller keeps it rooted across calls | From the allocator (16 bytes) | Object lock if shared | Corpus, unit tests | GC stress; `Rooted<T>` |
| Raw field access | 2,242 | Exact type tested first | As above; no reference kept across user code | Struct layout | No writer at the same time | As above | Checked pointer type; ASan |
| libc calls | 390 | Valid buffers, errno read at once | Caller owns buffers | C types | Blocking calls marked with `sync::blocking` | Module tests | ASan |
| Raw slices and copies | 175 | Pointer and length belong together | No growth or free meanwhile | Element type | Object lock | Properties for slices and `marshal` | ASan, Miri on pure parts |
| Pointer read and write | 75 | Initialized memory | Unique for writes | Must be aligned, or `_unaligned` | Varies | Indirect | Miri in `pon-gc` |
| `CStr::from_ptr` | 55 | NUL-terminated | C keeps it alive | None | None | C API tests | ASan |
| `_unchecked`, `assume_init` | 38 | Bounds or initialization proven before | - | - | - | Indirect | Property tests |
| Other C libraries | 35 | Library rules | Library handles | C types | Library rules | Module tests | ASan sees Pon's side only |
| `Box::from_raw`, dealloc | 32 | One owner, same allocator | Transfers ownership | Same layout | Finalizers run once | Indirect | ASan |
| Mutable statics, cells | 26 | No second access | Process lifetime | - | Exclusive | Indirect | Threaded tests |
| `transmute` | 24 | Same signature or layout | Code stays mapped | - | - | Corpus | Generate signatures from one source |

### 6.3 Most dangerous functions (S)

| Function | Must hold | Why dangerous | Check today |
|---|---|---|---|
| `collect_impl`, `abi.rs` | All root families are listed | One forgotten family frees live objects | GC stress, by hand |
| Any helper that holds objects in a `Vec` across user code; `scoped_roots`, `rooted.rs` | The buffer is registered | The scan cannot see the Rust heap; the most frequent defect so far | GC stress, by hand |
| `finalize_dict`, `finalize_set`, `finalize_frozenset`, `finalize_dict_subclass_instance`, `finalize_heap_instance`, `finalize_base_exception` | Nothing reads the block again | They free buffers and leave the pointers; causes B1 and the crash in B2 | None (fixed by 44) |
| `trace_dict`, `trace_set` | The block was not finalized | They follow those pointers | None |
| `Heap::collect`, `sweep`, `mark_pointer`, `pon-gc/src/lib.rs` | Bitmaps and index agree | Everything rests on them | Property and unit tests |
| `collect_stack_range_roots`, `pon-gc/src/lib.rs` | Range is a readable stack of a stopped thread | Reads raw words | None aimed at it |
| `scan_stack_mixed`, `walk_fp_chain`, `stackmap.rs` | Every native frame has a frame pointer; every pointer in a mapped frame is in its map | Skips mapped frames on purpose. A pointer held only in a register saved there would be missed (not shown to happen) | None |
| Naked shims for `enter_blocking_region`, `enter_stopped_state`, `sync.rs` | Registers are saved at the first instruction | Assembly for each architecture | Behaviour only |
| `FeedbackCell::ic_snapshot`, `ic_publish`, `feedback.rs` | Versions differ between types | They do not: each type starts at the same version (B4) | None |
| Entry casts in `abi.rs` (`PyCodeFn`) and `pon-jit/src/lib.rs` (`MainFn`) | Compiled signature equals the Rust type | A mismatch corrupts the call | Corpus |
| `HELPERS`, `abi.rs` | Rows equal the functions | Addresses are cast to `*const ()` | None (N6) |
| `cfunction_call` and method casts, `capi/mod.rs` | The method flags are right | C declares them | C API tests |
| `load_extension_module`, `capi/mod.rs` | No registered type outlives the library | Calls `dlclose` after types were registered (B23) | None |
| `member_descr_get`, `capi/typeobj.rs` | The object is of the declaring type | Reads at an offset without a check | None |
| `exact_tuple_mut`, `list_storage_mut`, `capi/containers.rs` | No other reference is alive | **Safe** functions that return `&'static mut`, so the compiler demands nothing | None |
| `dict_mut`, `set_mut`, `types/` | As above | `&'static mut`; at least marked unsafe | None |
| `call_c_address`, `native/big_cext.rs` | Address and argument words are right | `ctypes` calls any address. More than six words would return 0; its caller `cfunc_call` refuses them first | Module tests |

### 6.4 Native boundary (S)

| Topic | Today | Risk |
|---|---|---|
| Surfaces | C extensions rebuilt against `pon-runtime/include/`; a `ctypes` subset; bundled OpenSSL, SQLite, lzma, zstd, bzip2 | Three contracts |
| References | `Py_INCREF` counts a pin in one table under one mutex. `Py_REFCNT` is always 2 | Code that branches on the count; a scaling limit |
| Small ints | Passed to C as tagged values (`foreignize_type_result` returns them unchanged) | C code that reads `ob_type` directly reads an odd address. The [value contract](../contracts/value-representation.md) says tags are not part of the extension contract, so text and code disagree |
| GIL calls | `PyGILState_*`, `PyEval_SaveThread` do nothing | A C call that blocks inside them stalls every collection (B22) |
| C locks | `PyMutex_Lock` spins; `PyThread_acquire_lock` is a plain mutex | Possible deadlock with a stopped holder (E, not shown) |
| Tables | Eight tables, 376 entries; order and argument count agree between Rust and C (M, one-off script). Argument types not compared | N4 |
| Wheels | CPython binary wheels are refused | A good barrier |
| Tests | 26 Rust tests that compile C with the system compiler, without warnings or sanitizer | Not covered: threads, failed load, real packages |

### 6.5 Narrow first, or add tools?

Narrow first (E). Most past defects were roots that a type could have carried.
`Rooted<T>` and `alloc_traced` already do this. Next: finalizers that always
leave a block safe to trace, unsafe or closure-based versions of the safe
`&'static mut` functions, and helper rows generated from the function type.
Tools then guard the rest: GC stress sees missing roots, ASan sees freed
buffers. Commenting about 8,600 old blocks is not worth it; require it on changed
files.

## 7. Historical defects

51 defects from the first 40 pull requests and the commit history. Status at
`f567611`: fixed, unless the last column says otherwise. No GitHub issues exist.
The layer is the cheapest one that could plausibly have found the defect; it was
assigned afterwards (E). R: a resource or time check.

### 7.1 Collector and object lifetime

| # | Defect (commit of the fix) | Broken rule and cause | Why tests missed it | Regression test, or state | Layer |
|---|---|---|---|---|---|
| 1 | Automatic collection stops after the first survivors: **rearming** (`717eaba`; introduced `ec22ecf`) | Trigger compared two numbers that grow together | No test kept survivors and then allocated 64 MiB | `automatic_collection_waits_for_the_reachable_size` | L3, R |
| 2 | Garbage raises the threshold for its own collection (`284cc50`) | Trigger counted young and pending garbage | Test 1 checked the formula, not its input | `reachable_bytes_leave_out_young_and_finalizer_pending_garbage` | L3, R |
| 3 | **Finalizer roots** released in quadratic time (`2647ef9`, `dca257e`) | Search from the wrong end | Results were right, only slow | `finalizer_roots_are_released_after_a_large_batch`; passes on the old code too | R |
| 4 | **Idle JIT worker** thread per imported module (`717eaba`) | Constructor started the thread | Nothing counts threads | None. Now one driver per process, thread on first use | R, L1 |
| 5 | A failed worker start turns tier-up off silently (`32a40c5`) | Error thrown away | Nothing makes a start fail | None; logged once | L11 |
| 6 | **Set bucket index** 2338603393739812640, and a double free (`fcf776f`) | Closure cells were leaked boxes; contents not marked | Defect 1 kept collections from running | `run_keeps_closure_cell_values_alive_across_gc` | L11, L10 |
| 7 | Cell held only by a running frame loses its value (`806b72c`) | Same | Test 6 had an inner function | `run_keeps_frame_held_closure_cell_values_alive_across_gc` | L11, L10 |
| 8 | Bound methods and descriptors freed in use (`3170cf0`, `32a40c5`) | Leaked boxes | Needs a collection inside an argument | `run_keeps_bound_methods_and_descriptors_alive_across_gc` | L11 |
| 9 | Descriptors left untraced when another thread holds a lock (pull request 13) | Allocation kind depended on timing | Tests had one thread | None found | L5 |
| 10 | `re`, `csv`, `super` objects lose references (pull request 18) | Leaked boxes | Stress cases used constants, rooted elsewhere | `scripts/gc-stress/cover.py` | L11, L10 |
| 11 | Unread local freed before return (`51e03e8`) | Last use ended its life | Visible only through a weak reference | `run_keeps_unread_locals_alive_until_return` | L11, L10 |
| 12 | Function cached in a Rust static is freed (`284cc50`) | Static not a root | Hidden by 1 and 2 | `run_keeps_functions_cached_in_statics_alive_across_gc` | L11 |
| 13 | Operands of literals and patterns freed during hooks (`61752e9`) | Operand array not scanned | No hook collected | `run_keeps_literal_operands_alive_while_hooks_collect` | L11, L4 |
| 14 | Weak-reference callback freed too early (`793379c`) | Nothing held it | Tests kept it in a variable | `run_calls_weakref_callbacks_that_nothing_else_holds` | L11 |
| 15 | `sum`, set operators, `**kwargs`, class creation use freed values (`9792e6b`) | Values only in Rust buffers | As 13 | `builtins_keep_collected_values_alive` | L11, L0 |
| 16 | `__del__` finds its contents emptied (`e2a8d00`) | Native and user finalizers in any order | No order test | `user_code_runs_before_anything_it_reaches_is_finalized` | L3, L10 |
| 17 | `gc.collect()` in `__del__` hangs (`e2a8d00`) | Waits for its own lock | No nested request | `CollectingGuard`; no test named for it | L3 |
| 18 | A collection erases an exception in flight (pull request 33) | Finalizer code shared the error slot | Needs a collection between raise and handler | `run_keeps_exceptions_during_collections` | L11 |

### 7.2 Threads, processes and leaks

| # | Defect | Broken rule and cause | Why tests missed it | Regression test, or state | Layer |
|---|---|---|---|---|---|
| 19 | Collection waits forever (`9792e6b`) | A thread stopped with a lock another one waits for | One small thread script | `collections_do_not_wait_for_threads_that_wait_for_locks`; see B13 | L5, L6 |
| 20 | Forked child hangs (`9792e6b`) | Child kept the parent's threads | No fork test | `blocked_threads_do_not_hold_up_others` | L11, L6 |
| 21 | `pon-gc` tests fail in about 2 of 300 runs (pull request 33) | Tests share a flag; a test defect | Rare | Tests take turns | L1, L5 |
| 22 | Import in one thread changes another's globals (`7118612`) | One running module per process | No threaded import test | `threads_import_and_define_classes_independently` | L5, L10 |
| 23 | Threads corrupt a `deque` (`14c80a4`) | No lock on its storage | As 19 | `a_deque_survives_threads_and_changes_during_searches` | L5 |
| 24 | `deque` search reads old storage after `__eq__` changed it (`14c80a4`) | Borrow across user code | CPython's test crashed earlier | Same test | L3, L10 |
| 50 | Iterators, floats, bytes, wide ints, arrays never freed (pull requests 9, 17, 26-29) | Leaked boxes | Output was right | `run_reclaims_*` tests; weak references still leak (B11) | R, L3 |
| 51 | One leaked mutex per locked address (pull request 16) | Map only grew | As 50 | Unit tests of the 4,096 stripes | R |

### 7.3 Compiler and JIT

| # | Defect | Broken rule and cause | Why tests missed it | Regression test, or state | Layer |
|---|---|---|---|---|---|
| 25 | Memory quadratic in the parameter count (pull request 21) | One safepoint call per parameter | No large function | `wide_functions_load_bound_parameters_without_a_helper_call`. The fix left compile time quadratic; not measured since | R, L4 |
| 26 | Compile buffers keep their peak size (pull request 19) | Buffers reused for ever | No memory test | None | R |
| 27 | Loops without calls never collect (`7602c22`) | Trigger only at calls | Output was right | `run_collects_in_loops_that_make_no_calls` | R, L3 |
| 28 | Hot function ignores its `except` (`f3656bb`) | Tier 1 had no way to handlers | No test before and after getting hot | `handlers_still_catch_errors_after_many_calls` | L10 |
| 29 | Abort after hundreds of `exec` calls (`44d7340`) | 32-bit offsets over more than 2 GiB | Each test is a short process | `jit_code_uses_only_full_addresses` | L10, L4 |
| 30 | Tier 1 wrong for ordinary code: floor division, overflow, `1` for `True`, endless loops | Own arithmetic and own value forms | Tier comparison only in the full gate | Turned off by `936b943`, **replaced** by `d134c56`. `ordinary_code_does_the_same_after_many_calls`, `inline_int_operators_agree_with_the_runtime` | L10, L8 |
| 31 | `UnboundLocalError` hangs (`f3656bb`) | Raised under the runtime lock | No such test | `handlers_still_catch_errors_after_many_calls` | L10, L0 |

### 7.4 Language and library

| # | Defect | Broken rule and cause | Why tests missed it | Regression test, or state | Layer |
|---|---|---|---|---|---|
| 32 | Deep recursion overflows the native stack (`b884f92`) | Only compiled calls counted | Crashes outside the floor were not watched | `deep_native_recursion_raises_recursion_error`; nested source still open (B16) | L4, L1 |
| 33 | `bool(2**64)` is `False` (`d0cea05`) | Shortcut read a 64-bit field | No wide int as a condition | `run_treats_big_integers_as_true` | L10, L2 |
| 34 | Slices and ranges wrong at 64-bit limits (`6b8c261`) | `i64` overflow | No limit values | `ranges_and_slices_have_no_limits` | L2, L6 |
| 35 | `items[3:1] = [9]` aborts (`5b22601`) | Bounds not ordered | No reversed bounds | `slices_may_end_before_they_start` | L2, L10 |
| 36 | `[0, 1] * sys.maxsize` aborts (`5b22601`) | Allocation that cannot fail | No size limits tested | Fixed for repetition only (B17) | L2, L11 |
| 37 | Short `marshal` input aborts (pull request 24) | Trusted a claimed length | Valid data only | `claimed_lengths_do_not_reserve_memory_for_missing_items` | L4, L2 |
| 38 | Code objects of different functions are equal (pull request 24) | Body not compared | Round trips only | `function_code_equality_tells_bodies_apart` | L10, L9 |
| 39 | `os.chmod` advertised but fails on Linux (pull request 24) | List not tied to behaviour | Module not in the floor | `advertised_os_capabilities_work` | L1 |
| 40 | `Decimal(1 << 20000)` fails (pull request 24) | User limit on internal conversion | Module did not load | `decimal_is_exempt_from_the_int_digit_limit` | L10 |
| 41 | `m == m` false for some memoryviews (pull request 25) | New comparison code | One format tested | `comparisons_follow_cpython_for_slices_views_and_code` | L2, L10 |
| 42 | Wrong `os.sysconf` numbers on Linux (pull request 2) | Constants of another system | No Linux test | `run_sysconf_accepts_native_names_and_checked_integers` | L1, L10 |
| 43 | Undecodable file names lose bytes (pull requests 3, 5) | Lossy decoding | UTF-8 names only | `surrogateescape_preserves_bytes_and_distinct_filenames` | L2, L1 |
| 44 | View reads freed memory after a `bytearray` grows (pull request 30) | Buffer moved under a view | No resize with a live view | `run_changes_buffers_in_place_without_invalidating_views` | L3 |
| 45 | Operator order, sorting and base-class checks differ (`b4338d1`) | Incomplete lookup rules | Simple classes only | Hypothesis suite, `test_operator_methods` | L10 |
| 46 | Closing `io.FileIO(path)` crashes (pull request 30) | No constructor | Module did not load | `run_constructs_file_io_objects` | L1 |
| 47 | `BufferedReader` frees memory of the collector (`9792e6b`) | Two owners | Module not in the floor | `run_cli.rs` reads through a Python raw object | L1, L4 |
| 48 | `os.listdir(fd)` lost in a merge (`f0151c9`) | Conflict resolved wrongly | Nothing tested it | Same test as 43 | L9, L0 |
| 49 | Shard merge drops the CPython version (`6479a31`) | Two branches disagreed | Each tested alone | Merge test in `pon-conformance/src/full.rs` | L1 |

### 7.5 The set bucket-index panic

- Symptom: a set with one entry read bucket 2338603393739812640. As bytes this
  is the text `" object "`, so a string had taken over the freed table.
- Chain: defect 1 kept collections from running. After its fix, a value held
  only by a closure cell was finalized, its table was reused, and a lookup read
  it. The cells date from 2026-07-01, the exposure from 2026-12-13: **one defect
  hid the other for five months**, and all CI jobs were green on the commit
  that corrupted memory.
- Status: the cells are roots now (6, 7). That this set hung on a cell was never
  proven, so the evidence is strong but indirect.
- What remained: `finalize_set` left dangling tables, so the next missing root
  would fail in the same way. It did: B1. Pull request 44 changes that.
- Smallest case: a list captured by a closure, three `gc.collect()` calls, then
  allocation.

### 7.6 What would prevent the families

| Family (rows) | General property | Exists | Cost (E) |
|---|---|---|---|
| Missing roots (6-15, 18) | Same output at every collection period with freed slots poisoned | `scripts/gc-stress/run.sh`, `PON_GC_STRESS` | Low: about 130 CPU s for the corpus at period 100 (M) |
| Finalizers, trigger (1, 2, 16, 17, 27) | After any order of allocate, drop, collect and finalize, kept objects are whole and counts agree | `pon-gc/src/properties.rs`, without finalizers | Low: extend it |
| Type limits (33-36, 41) | Result equals a big-integer or list model | `pon-runtime/src/properties.rs` | Low |
| Tiers differ (28-30) | Cold, hot and AoT runs agree | `run_cli.rs`, AoT floor | Low; thresholds need a switch |
| Language rules (31, 38, 40, 45) | Equal to CPython | Corpus, Hypothesis | Low |
| Locks (9, 19, 20, 22, 23) | No blocked wait outside a safepoint; no unlocked storage | Threaded scripts | Medium |
| Growth (3, 4, 25, 26, 50, 51) | Twice the work with the same live data does not grow the heap | `PON_GC_STATS` | Low |
| Untrusted input (32, 37) | Any input gives a value or an exception | `marshal` properties | Low |

First method that found each defect: review 13, ad hoc scripts 11, real
workloads 10, CPython's tests 6, GC stress 4, generated programs 3, proptest 1,
not stated 3. **These are not detection rates.** Work concentrated on memory
growth, so that family is over-represented, and layers were assigned with
knowledge of the defect.

## 8. Open and newly confirmed defects

Run on a clean release build of `f567611` against CPython 3.14.0, unless marked.
Scripts are under `docs/verification/evidence/`; the last column gives the path
there. F and C names in brackets are those used in the experiments and the evidence.
The [plan](plan.md#12-work-packages) says which package fixes what.

| # | Defect | Broken | Cause (S) | Result on 41e4336 (44) | Missed because | Evidence |
|---|---|---|---|---|---|---|
| B1 | **Use after free without any GC call**: an old dict or set whose only holder is a young dead container. Crash in 15 of 15 runs with large tables | G4, G5 | The holder is kept but not traced; the table's finalizer leaves its pointers | **Fixed**, 0 of 15. Valgrind: 0 errors in all 8 cases, against 300 or 600 in each on f567611 | Small tables do not crash; poison does not cover them | `fuzz-asan/repro/young_auto.py`, `young_holder.py` |
| B2 (F1) | **Use after free, or lost attributes**: a dead object fetched through a weak reference in `__del__` or a callback. Wrong in 5 of 5 | G6 | Weak references are cleared after user code ran | **Fixed** by 43, 5 of 5 right; Valgrind 0 errors, against 16 | No stress case has a weak reference in `__del__` | `defects/findings/f1_dd.py`, `f1_weak_only.py` |
| B3 | `__module__` of `io.StringIO`, `pickle.PickleBuffer`, `_curses.window` is freed and reads as another string; SIGSEGV with stress period 10 | O6 | String held only by a leaked type box | **Still there**, all three | Corpus not run under stress | `differential/repro/stringio_module.py`, `picklebuffer_module.py` |
| B4 (C1) | **Attribute lookup returns another class's attribute** with two threads at one call site: about 1 in 4 to 15 million lookups | E6 | The version doubles as sequence number, and every type starts at the same version (`object.rs`, `VERSION_TAG_SEED`) | **Still there**: a wrong value in round 13,640,802; the run was stopped after 150 s | Loom checks copies; no threaded cache test | `miri-loom/c1.py`, `check/plain.rs` (finds it in about 1 ms) |
| B5 | `with a, b:` does not call `a.__exit__` if `b.__enter__` fails or `b.__exit__` raises. Locks stay held | E8 | `lower_with_stmt` enters all managers before it protects the body | **Still there** | Corpus program exists but is not listed | `differential/repro/with_enter_fails.py`, `with_exit_minimal.py` |
| B6 | `RLock.acquire` ignores `blocking` and `timeout`; it waits and returns `True` | Language | `rlock_acquire_entry` never reads its arguments | **Still there** | No test | `defects/findings/rlock.py` |
| B7 | After `except E as name`, `name` stays bound to the exception, in functions and in modules | Language | `lower_handler_bodies` never clears the name. `clear_handler_name` runs for `except*` only, and stores `None` instead of unbinding | **Still there** | Unlisted program | `differential/repro/except_name_unbound.py` |
| B8 | `:=` in a comprehension does not bind the name outside | Language | A comprehension is its own function | **Still there** | Unlisted program | `differential/repro/walrus_comprehension.py` |
| B9 | `a, b = iterator` reads the iterator to its end; an endless one exhausts memory | Language | `pon_unpack_seq` collects all values first | **Still there** | Unlisted program | `differential/repro/unpack_consumes.py` |
| B10 | `len()` of a `MagicMock` ignores the set value | Language | Not found | **Still there** | Unlisted program | `differential/repro/special_method_descriptor.py` |
| B11 (F2, F3) | Weak references are never freed (500,001 counted, CPython 1), and a callback runs although its reference was dropped | G8 | Leaked boxes in a global table, `types/weakref.rs` | **Still there** | No growth test for them | `baseline/weakref_lifetime.py` |
| B12 (F5) | A dict that grows during iteration raises nothing; the loop can run for ever | K5 | `PyDictIter` stores no size | **Still there** | No such test | `baseline/grow_while_iterating.py` |
| B13 (F4) | `__del__` that starts and joins a thread hangs (stopped at 15 s) | G12 | Other threads stay stopped while finalizers run | **Still there** | No such test | `baseline/del_joins_thread.py` |
| B14 (F6) | `gc.disable()` does not stop automatic collections | Language | `maybe_auto_collect` does not read the flag | **Still there** | `test_gc` not in the floor | `baseline/gc_disable.py` |
| B15 (C3, C5) | A non-daemon thread is abandoned at exit; `interrupt_main()` interrupts the calling thread | Language | Nothing calls `native_shutdown`; `native_interrupt_main` raises at once | **Still there** | Thread modules not in the floor | `baseline/non_daemon_exit.py`, `interrupt_main.py` |
| B16 | Deeply nested source aborts the process (parentheses: 3,917 levels compile, 3,952 do not) | Any source gives a result or an exception | Native recursion in parse or lowering | **Still there** | No depth test | `fuzz-asan/repro/deep.py`, `literal_eval.py` |
| B17 | Huge sizes abort instead of `MemoryError`: `bytes`, `bytearray`, `<<`, `ljust`, `zfill`, wide `format` (6 of 8 cases) | As 36 | Allocation that cannot fail | **Still there** | Only repetition is tested | `baseline/huge_size.py` |
| B18 | An error in an imported module becomes `ImportError`; `pon run FILE` ends with 1 for `sys.exit(7)` and for `sys.exit()` | E1, language | `load_source_module` turns the error into text; the exit status is lost between commands | **Still there** | No test of either | `defects/findings/import_exc/main.py`, `exit_forms.py` |
| B19 | Large exponents and shift counts fail when the result is small; `__context__` can form a cycle | Language | `pow_int`, `shift_int`; `set_exception_links` tests only the direct case | **Still there** | Not generated | `defects/findings/pow_shift.py`, `context_cycle.py` |
| B20 | `locals()` misses names or raises `UnboundLocalError`; `assert` uses a rebound `AssertionError` | Language | The set of names is fixed from the source order while lowering | **Still there** | No such program | `baseline/locals_and_assert.py` |
| - | Smaller: `marshal.dumps` with a slice in a set, equal nested sets written differently, `repr(slice)`, `time.process_time()`, quadratic `frozenset(range(n))`, `bytearray([1, 2, 3])` raises `TypeError` | Language | `object_sort_key` for `marshal`; others not analysed | **Still there**, except `frozenset(range(n))`, which is fast now | Not covered | `fuzz-asan/repro/` |

Not observed; from a model or from reading only:

| # | Finding | Basis |
|---|---|---|
| B21 (C2) | A signal can stay unnoticed until the next one | Loom on the real atomics fails; passes with `AcqRel`. Cannot happen on x86-64; not observed on arm64. `mark_signal_pending` |
| B22 | A C extension that blocks inside `Py_BEGIN_ALLOW_THREADS` stalls every collection | `capi_eval_save_thread` does nothing; the collector waits without limit |
| B23 | After a failed extension load, registered C types point into an unmapped library | `load_extension_module` calls `dlclose` after `PyPon_SetCapi` |
| B24 (C4) | Objects held by a thread that C code created may be freed | `push_registered_thread_roots` skips threads without a stack base; nothing in `capi/` sets one |

Tests that would keep these fixed: a new weak-reference case in
`evidence/property/gcstress/cover-new-cases.patch` (B2), the corpus once with GC
stress 100 and poison (B3), the threaded cache test (B4), and the unlisted
corpus programs (B5, B7-B10). B1 needs a new case with a large table, and B6 a
new test.

## 9. Limits

- Only Linux x86-64 was available. Nothing here was measured on macOS or arm64.
- The unsafe inventory works by category (section 6). Whether single C API
  functions mishandle tagged ints was not checked.
- Historical causes come from commits and pull-request texts; old commits were
  not rebuilt.
