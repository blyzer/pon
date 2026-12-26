# CPython 3.14.0 baseline

The initial Linux x86-64 run used Pon at d0a1717 with diagnostic changes, Rust nightly-2026-04-29, CPython 3.14.0, four workers and the default 120-second timeout per process. These counts describe modules. The curated JIT and AoT corpora have independent floors.

| Result | Modules | Interpretation |
|---|---:|---|
| Matching outcomes | 40 | Six had no successful tests |
| Different outcomes or incomplete Pon execution | 473 | Includes 19 timeouts and 11 signal exits |
| Excluded by the existing ledger | 125 | Never executed |
| Unsupported | 111 | Reference process did not supply comparable outcomes |
| Total | 749 | All discovered files |

All 40 matches repeated in a separate run. The committed floor protects 34 of those modules, covering 316 successful reference tests.

The driver compares individual test IDs, outcomes and process exit codes. Matching empty results, skips and shared errors can satisfy equality. The floor requires at least one successful test in a matching module. Independent reference checks found no tests in `test.leakers.test_selftype`, a loader error in `test.test_math` and only skips in `test_bigaddrspace`, `test_dtrace`, `test_math_property` and `test_threadedtempfile`.

## Priorities

1. **Prevent process crashes.** Eleven modules terminated by signal. Start with `test.test_copy`, `test.test_dictviews`, `test.test_exception_group` and `test.test_isinstance`, which reported stack overflow. Reproduce each in isolation and check that recursion ends in a catchable Python exception where CPython does. Since this baseline, recursion inside the runtime raises `RecursionError` (see `pon-runtime/src/stack_guard.rs`), and these four modules run to the end. Compiling deeply nested source still overflows the stack.
2. **Accept named sysconf keys.** 100 failures reached `asyncio.selector_events` and reported “sysconf must be an integer”. The module calls `os.sysconf('SC_IOV_MAX')`. In `pon-runtime/src/native/os.rs`, `os_sysconf` calls `single_int_arg` even though the file contains `confname_arg` and `SYSCONF_NAMES`. Test string and integer forms, unknown keys, and import of asyncio.
3. **Support filesystem surrogate escapes.** 239 failures reached `test.support.os_helper` and failed decoding byte 0xff. Its probe decodes invalid UTF-8 with `surrogateescape`. The runtime documents its strict fallback in `pon-runtime/src/native/codecs.rs`. Test lossless round trips through filesystem encode/decode including lone surrogates. Recheck affected imports before claiming additional passes.
4. **Separate reference skips from harness problems.** Of 111 reference issues, 57 ended in SkipTest and 14 in ResourceDenied. Investigate the remaining cases, including the module loader for test_math, before extending coverage. Preserve the exclusion ledger.
5. **Recheck the 87 outcome mismatches and 19 timeouts.** Use individual selectors to separate deterministic differences from resource contention. Start with `test.test_unicode_identifiers`, where an independent run also showed differing outcomes.

## Reproduce

Run from the repository root with CPython 3.14.0 on PATH as python3.14.

```sh
cargo run --locked -p pon-conformance -- --suite cpython-full --check-floor --jobs 4 > cpython-full.json
python3.14 scripts/conformance_report.py cpython-full.json
cargo run --locked -p pon-conformance -- --suite cpython-full --modules test_bool test_unary
```

CI saves the JSON even on a floor regression. Inspect the raw diagnostic for each group before assigning a cause. To raise the floor, repeat the full run with `--update-floor` in place of `--check-floor`, review the diff and retain only repeatable matches. Floor operations require an unfiltered, unsharded run.

An update fails if any protected module regresses. Investigate regressions before updating. An intentional change to coverage requires a separately reviewed edit to the floor and ledger.

On Linux, install the wide-character panel and curses development libraries (Ubuntu packages them in `libncurses-dev`). ELF links `panelw` and `ncursesw` to match the runtime's wide-character calls. On macOS the system `panel` and `ncurses` libraries expose those symbols. CI splits discovery across four runners with two workers each. Each runner uploads its own scoreboard. The final job uses `--suite cpython-full --check-floor --merge-shards shards` to combine the files in the directory. It validates the revision, checks the ledger and requires every discovered module exactly once before applying the same floor as a local run. A failed shard can be retried independently.

To reproduce the Linux CI settings for shard 1 with two workers, run

```sh
PON_FULL_LIMIT_MEMORY=1 PON_FULL_DIAGNOSTICS=1 \
  cargo run --locked -p pon-conformance -- --suite cpython-full \
  --shard 1/4 --jobs 2 > shard-1.json
```

CI allows 150 minutes per shard. The memory setting caps virtual address space at 4 GiB per process on 64-bit Linux. The full suite limits captured stdout and stderr to 16 MiB each per child. Diagnostics on stderr identify the module and interpreter and report elapsed time and sampled peak resident memory (`VmHWM`) and virtual address space (`VmPeak`) from Linux procfs. Samples can miss short peaks and exclude descendants.

### Shard 1 memory observations

[Shard 1 at `52c6c2e`](https://github.com/blyzer/pon/actions/runs/49105576161/job/151053298483) passed the aggregate floor with the other three shards. Review these Pon outcomes before raising the floor.

| Module | Sampled peak RSS (KiB) | Outcome |
|---|---:|---|
| `test.test_zlib` | 1,910,788 | No exit code |
| `test.test_queue` | 1,856,744 | Timed out after 120 seconds |
| `test.test_http_cookies` | 1,804,184 | No exit code |
| `test.test_pickle` | 1,666,432 | No exit code |

That run recorded RSS alone. It cannot establish whether any process reached the address-space limit or why the earlier runner disconnected. Compare future peak virtual memory readings with the 4,194,304 KiB limit. A failed allocation can leave the recorded peak below the limit.
