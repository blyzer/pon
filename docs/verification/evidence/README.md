# Evidence for the verification study

Scripts and patches behind [experiments.md](../experiments.md). Nothing here is
built or run by CI. The base commit is f567611.

- Every `.patch` file was checked on its own with `git apply --check` on f567611.
  Run `git apply PATH` from the repository root, `git apply -R PATH` to undo.
- `PON` below is a built `pon`; `python3.14` is CPython 3.14.0. Paths are relative
  to this folder unless they start with a crate name.
- Set `ulimit -c 0` first. Several scripts crash the process on purpose.
- Some copies differ from what was run: paths were made relative, comments were
  shortened, one patch header was corrected, and `asan-slot-poison.patch` now includes the first ASan patch. The
  crate in `miri-loom/standalone/` was not built again after that change.
- Raw logs, binaries and measuring scripts are not included.

## Programs that show real defects

Run each with `PON run FILE` and with `python3.14 FILE`, and compare. "Wrong"
describes f567611; the status today is in `experiments.md`.

| File | Wrong result on f567611 |
|---|---|
| `fuzz-asan/repro/young_auto.py` | SIGSEGV after a few seconds, no `gc` call needed |
| `fuzz-asan/repro/young_holder.py KIND HOLDER N` | The same with `gc.collect()`. Try `dict list 20000`. With `N` = 100 only ASan or Valgrind shows it. KIND: `set`, `dict`. HOLDER: `list`, `tuple`, `dict`, `obj` |
| `defects/findings/f1_dd.py` | F1: SIGSEGV or unrelated keys. CPython: `kept is None: True` |
| `defects/findings/f1_weak_only.py` | F1: 50 of 50 instances lost their attributes |
| `miri-loom/c1.py 60000000 0 0` | C1: `A().tag` gives `'B'` a few times in 60 million lookups (about 150 s) |
| `differential/repro/stringio_module.py`, `picklebuffer_module.py` | `False`: the `__module__` string was freed |
| `differential/repro/type_module_after_gc.py` | Lists every built-in type whose name strings changed |
| `differential/repro/with_exit_minimal.py`, `with_enter_fails.py` | The first manager's `__exit__` is not called |
| `differential/repro/except_name_unbound.py` | The name stays bound after the handler |
| `differential/repro/walrus_comprehension.py` | Stale value, then `NameError` |
| `differential/repro/unpack_consumes.py` | `empty`; CPython prints 3 |
| `differential/repro/special_method_descriptor.py` | Last line: `len()` of a `MagicMock` ignores the return value set for `__len__` |
| `defects/findings/rlock.py` | `acquire(False)` waits and returns `True` |
| `defects/findings/exit_forms.py PON run` | Exit status 1 for `sys.exit(7)`. Run it with CPython; the arguments are the command under test |
| `defects/findings/import_exc/main.py` | `ImportError` instead of `RuntimeError` |
| `defects/findings/pow_shift.py` | `ValueError` for `1 ** 2**40` and similar |
| `defects/findings/context_cycle.py` | A `__context__` chain that never ends |
| `fuzz-asan/repro/deep.py paren 10000`, `literal_eval.py 10000` | Process aborts |
| `fuzz-asan/repro/slice_set.py`, `rt1.py` | `marshal.dumps` refuses a slice in a set. `rt1.py` is the input that fuzzing found |
| `fuzz-asan/repro/nested_sets.py` | Equal nested sets are written differently |
| `fuzz-asan/repro/slice_repr.py` | `<object>` |
| `fuzz-asan/repro/build_time.py` | `frozenset(range(n))` is quadratic; takes about half a minute |
| `fuzz-asan/repro/hello.py` | Nothing wrong: the small program used for the ASan and Valgrind overhead |

### Probes from the source audit

`baseline/` holds the audit's own probes. They are not part of the experiments and
have no entry in `experiments.md`; their results are in
[baseline.md](../baseline.md), section 8. Compare them with CPython in the same way.

| File | Question |
|---|---|
| `del_joins_thread.py` | Does a `__del__` that waits for a thread hang? |
| `gc_disable.py` | Does `gc.disable()` stop collections? |
| `grow_while_iterating.py` | Is a dict or set that grows during iteration reported? |
| `huge_size.py EXPR` | `MemoryError` or an abort for huge sizes |
| `interrupt_main.py` | Which thread gets the interrupt? |
| `locals_and_assert.py` | `locals()` and `assert` in unusual places |
| `non_daemon_exit.py` | Does the process wait for its threads? |
| `weakref_lifetime.py` | Do dropped weak references go away and stay silent? |
| `unsafe_count.py [REPOSITORY]` | Counts unsafe Rust per crate and file |

## Planted defects

`defects/catalog.md` describes D01 to D12. Apply `defects/Dxx.patch`, build, then
run `defects/triggers/Dxx.py` (D11 with `PON_OPTIMIZE=1 PON_SYNC_TIERUP=1`).
For D01 to D04 copy `defects/triggers/gc_triggers.rs` to `pon-gc/tests/` and run
`cargo test -p pon-gc --test gc_triggers -- --test-threads=1`.

## Test patches

| Patch | What it shows | How to run |
|---|---|---|
| `property/harness/1-property-tests.patch` | New properties: finalizers, instances with weak references, dict keys whose `__eq__` changes the dict, int against float, sets with iterators and copies | `cargo test -p pon-gc --lib properties`, `cargo test -p pon-runtime --lib properties`. `weak_references_give_intact_objects` and `instances_from_weak_references_are_intact` fail on f567611: that is F1 |
| `property/gcstress/cover-new-cases.patch` | Two cases that find F1 and D08 | `scripts/gc-stress/run.sh PON 0 10`; `c_weakref_in_del` fails on f567611 |
| `mutants/gaps-all.patch` | Five tests that close 25 test gaps in pon-gc | `cargo test -p pon-gc --lib` |
| `kani/harnesses.patch` | 18 Kani harnesses and the exhaustive tests | Tests: `cargo test -p pon-gc --lib exhaustive`, `cargo test -p pon-runtime --lib exhaustive -- --nocapture`, `... int_float_boundaries`. Kani 0.69.0: `cargo kani -p pon-runtime --harness s1_remove_one_of_two -Z stubbing`. Limit the memory: some harnesses use all of it |
| `differential/manifest-17.patch` | Lists 17 corpus programs that pass today | `cargo run -p pon-conformance -- --suite cpython --check-floor`, also with `PON_GC_STRESS=100 PON_GC_POISON=1` |
| `differential/fuzz-exit-and-env.patch` | The fuzz suite fails on a difference and passes the mode variables on | `cargo run -p pon-conformance -- --suite fuzz --seed 42 --count 50` |

## Changes to the product, for experiments only

| Patch | What it does | How to use |
|---|---|---|
| `differential/hot-tier-switch.patch` | Optimizer thresholds from `PON_TIER_CALLS` and `PON_TIER_LOOPS`; one line per optimized function in the file named by `PON_TIER_LOG` | Set both to 1 with `PON_OPTIMIZE=1 PON_SYNC_TIERUP=1` |
| `fuzz-asan/asan-stack-scan.patch` | Keeps ASan from checking the conservative stack scan | Included in the next one; on its own it finds no missing root |
| `fuzz-asan/asan-slot-poison.patch` | **Contains the patch above.** Also marks free slots of the collector as unreadable | See below |
| `miri-loom/miri-provenance-fix.patch` | One word in `Span::new`; without it Miri stops at the first test | `MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-permissive-provenance" cargo miri test -p pon-gc --lib` |
| `miri-loom/loom-switch-handshake.patch` | Builds `pon-gc/src/handshake.rs` with Loom's types under `--cfg loom` | Copy `miri-loom/pon-gc-tests/loom_handshake.rs` to `pon-gc/tests/`; `BOUND=3 RUSTFLAGS="--cfg loom -Cforce-frame-pointers=yes" cargo test --release -p pon-gc --test loom_handshake -- --nocapture --test-threads=1` |
| `miri-loom/loom-switch-feedback.patch`, `loom-extract-signal.patch` | The same for `pon-runtime/src/feedback.rs` and for the pending-signal state, which moves to its own file | See below |

**ASan.** Apply `asan-slot-poison.patch`, then:

```sh
export RUSTFLAGS="-Cforce-frame-pointers=yes -Zsanitizer=address"
export ASAN_OPTIONS=detect_stack_use_after_return=0:detect_leaks=0:quarantine_size_mb=16:allocator_may_return_null=1
cargo test --locked --target x86_64-unknown-linux-gnu -p pon --no-fail-fast -- --test-threads=2
```

The recorded run (835 CPU s) used this command, but its environment was not saved. It
had 8 failures of 52 CLI tests on f567611: 3 real, 5 limits of the tool. Four of the
five go away with the last two options above. Expect 4 failures: the 3 real ones and
`deep_native_recursion_raises_recursion_error`, which has to be skipped.

**Valgrind.** No patch:
`valgrind --smc-check=all --undef-value-errors=no --error-exitcode=9 PON FILE`.

**Cache and signal races.** Apply the last two Loom patches. Then, in
`miri-loom/standalone/`:

- `cargo test --release --test plain -- --nocapture --test-threads=1` runs
  `check/plain.rs`, ordinary threads on the real files. `c1_equal_versions`
  fails on f567611 within a few milliseconds.
- `RUSTFLAGS="--cfg loom" cargo test --release --test loom_feedback --test loom_signal -- --nocapture`
  runs the models. `equal_versions` (C1) and `second_signal` (C2) fail on f567611.

**Z3.** `kani/index_table.py` needs the `z3-solver` package. It proves five
lemmas about a hand-written model of the set's index table; `--broken` uses the
test of D05. It does not read the Rust code.

## After pull request 44

Checked with `git apply --check` against its head 41e4336: `D03.patch` and
`D07.patch` no longer apply. `kani/harnesses.patch` applies, but its set tests
call `replace_entries`, which is gone there, and unwrap functions that no longer
return a `Result`. They need small edits. No patch was built on that commit.
