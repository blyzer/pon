# Twelve planted defects against f567611

Each patch applies alone and compiles (`cargo check -p pon`). Each trigger in
`triggers/` passes, or prints what CPython prints, on the clean build and fails
on the patched one. So no patch is an equivalent change.

"cargo test" means the tests of pon-gc, pon-runtime and pon with
`PROPTEST_RNG_SEED=42`, as in `scripts/gate.sh`; for D11 pon-codegen, pon-jit
and pon.

| Id | File and function | Mistake | Symptom | Caught by `cargo test`? |
|---|---|---|---|---|
| D01 | `pon-gc/src/lib.rs` `HeapState::sweep` | The index of large objects is not marked stale after a sweep | A live object above 1 KiB is freed in a later collection | Yes: proptest `collections_keep_exactly_what_is_reachable` |
| D02 | `pon-gc/src/lib.rs` `alloc_small` | Off by one in the zeroing watermark | The highest slot of a span is reused with its old contents | Yes: `freed_slot_memory_is_reused_and_zeroed`, the same proptest, one `run_cli` test |
| D03 | `pon-gc/src/lib.rs` `Heap::collect` | `reachable_bytes` is measured after dead objects with `__del__` were marked | Garbage postpones its own collection; memory keeps growing | No |
| D04 | `pon-gc/src/handshake.rs` `GcHandshake::resume` | The flag is cleared without the lock | Lost wake-up: a stopped thread sleeps on | No |
| D05 | `pon-runtime/src/types/set_.rs` `remove_entry` | The wrong neighbour is tested before a removal marker is dropped | Elements vanish, duplicates appear | Yes: proptest `sets_match_a_list_of_elements`, one `run_cli` test |
| D06 | `pon-runtime/src/types/dict.rs` `find_entry_index` | After a user `__eq__` changed the dict, the old index is used | Value of another key, or an index panic | No |
| D07 | `pon-runtime/src/types/set_.rs` `replace_entries` | The bucket table is kept when all elements are replaced (`&=`, `-=`) | Index panic at the next lookup | Yes: `run_cli` `numbers_text_and_sequences_match_cpython_at_the_edges` |
| D08 | `pon-runtime/src/abi.rs` `collect_impl` | `atexit::gc_held_roots()` is left out | The exit callback is freed and does not run | No, but the compiler warns that the function is unused |
| D09 | `pon-runtime/src/native/marshal.rs` `Decoder::peek_byte` | The bounds check is left out | `marshal.loads(b"{")` aborts the process | Yes: proptest `damaged_data_is_handled` |
| D10 | `pon-runtime/src/abstract_op.rs` `rich_compare_numeric` | An int on the left is rounded to a float before comparing | `2**53 + 1 == 2.0**53` is `True`, the mirrored test `False` | No, but the Hypothesis step of CI catches it |
| D11 | `pon-codegen/src/baseline/small_int.rs` `lower_binary` | Shift limit `<= 64` instead of `< 64` | `5 >> 64` gives 5 in optimized code | Yes: `run_cli` `inline_int_operators_agree_with_the_runtime` |
| D12 | `pon-runtime/src/abi/exc.rs` `set_exception_links` | The check that an exception is not its own context is gone | `raise e` in its handler makes `e.__context__ is e` | No |

The defects were chosen by hand after reading the tests. **The table is not a
detection rate.** Two choices were changed because of the tests: D03 was placed
where an existing unit test does not look, and a first D02 was replaced because
it crashed almost every program.

Notes on the triggers

- D01 to D04 have direct Rust tests in `triggers/gc_triggers.rs`.
- D03: the Rust test is exact. The Python program needs 1.5 million live objects.
- D04: the Rust test lost a wake-up within 8 rounds in 5 of 5 runs; the clean
  build ran 300,000 rounds without one. The Python program did not hang in 3 runs.
- D11: run with `PON_OPTIMIZE=1 PON_SYNC_TIERUP=1`. The optimizer is off by default.
