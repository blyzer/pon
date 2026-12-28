<p align="center">
  <img src="assets/hero.png" alt="pon — Python, compiled to metal — no interpreter" width="100%" />
</p>

# pon

`pon` is a JIT & AoT native compiler and runtime for Python 3.14, written in Rust. There is no interpreter and no bytecode: every module is parsed with the ruff parser, lowered to one shared IR, and compiled to machine code through Cranelift — either just-in-time inside the process (`pon run`) or ahead-of-time into a standalone native executable (`pon build`). Memory is managed by a Green Tea garbage collector instead of reference counting, and correctness is enforced by a byte-exact differential harness against stable CPython 3.14.x using the vendored v3.14.0 corpus.

The end goal is the bun/v8 of Python: a runtime that passes the CPython test suite, runs a multi-tier JIT well past CPython, ships single-binary executables, and includes batteries (package manager, tooling) out of the box. The project is under heavy active development — see [Status](#status) for what is true today versus where it is going.

## Quickstart

```sh
# JIT: parse → IR → Cranelift → run, in-process
printf 'def add(a, b):\n    return a + b\n\nprint("hello, world")\nprint(add(2, 3))\n' > hello.py
cargo run -p pon -- run hello.py

# AoT: same IR through cranelift-object, linked into a native executable
cargo run -p pon -- build hello.py -o hello
./hello
```

Both paths print the same bytes CPython would. That property is not aspirational — it is the exit gate of the conformance suite (see [Conformance](#conformance--testing)).

```
pon run <file> [args]
pon build <file> -o <out> [--allow-dynamic] [--opt] [--target <triple>]
pon repl
pon -c 'print(40 + 2)'
pon - < script.py
```

## Architecture

<p align="center">
  <img src="assets/architecture.png" alt="pon workspace architecture" width="100%" />
</p>

One IR, two backends, one runtime ABI. Every tier — baseline JIT, optimizing JIT, and AoT — lowers the same IR and calls the same `pon_*` helper functions:

```
source.py
   │ ruff parser (pinned 0.14.0, PythonVersion::PY314)
AST ──> PON IR (pon-ir, one IR for every tier)
   │
   ├── pon run:   pon-codegen ──> cranelift-jit ──> native code in process
   │                 tier-0 baseline (all boxed)
   │                 tier-1 (off by default): inline small ints, OSR, background compile
   │
   └── pon build: pon-codegen ──> cranelift-object ──> object file ──> linked executable
   │
pon-runtime  (object model, builtins, NULL-sentinel pon_* ABI)
pon-gc       (Green Tea garbage collector)
```

**Object model:** CPython's heap object layout minus the refcount header. Errors cross the ABI as NULL sentinels, not unwinding. Integers are arbitrary-precision (`num-bigint` behind `PyLong`); small ints are tagged words, which the optimizing tier handles inline.

**Tiering:** tier-0 compiles everything boxed with no type feedback and is the correctness baseline. The optimizing tier adds inline paths for small ints. It is experimental and off by default; `PON_OPTIMIZE=1` turns it on, also for `pon build --opt`. Runtime helpers feed `FeedbackCell` type profiles from the first execution; with it on, hot functions recompile on a background thread and running loops enter the optimized code via on-stack replacement.

**GC:** the Green Tea collector owns all Python objects. Tier-0 JIT frames are scanned precisely through Cranelift user stack maps. Tier-1, AoT and native frames are scanned conservatively, with a register-flush trampoline at safepoints.

For a source-oriented walkthrough, see the [codebase guide](docs/codebase/README.md):
it maps every workspace crate, records the AST → IR → native-code shape, and
documents the runtime ABI/GC/package-manager flows with diagrams. The guide
also explains an important boundary decision: pon is implemented in Rust, while
its generated-code and embedder-facing surfaces use C-compatible conventions.

The C-extension compatibility surface includes
[`pon-runtime/include/pon_capi/runtime.h`](pon-runtime/include/pon_capi/runtime.h)
and its inline implementation. The generated-code helper ABI source of truth
is the Rust helper table in [`pon-runtime/src/abi.rs`](pon-runtime/src/abi.rs),
with the public version and layout façade in [`pon-abi/src/lib.rs`](pon-abi/src/lib.rs);
the C API family tables are the corresponding compatibility surface for native
extensions.

For the source-rebuild contract, object/type and GC ownership rules, current
loader behavior, and the limits of CPython ABI compatibility, see the
[native C-extension contract](docs/contracts/capi.md) and
[compatibility design](docs/designs/native-extension-compatibility.md). The
[X2 transfer assessment](docs/designs/x2-transfer-assessment.md) distinguishes
reusable verification/optimization ideas from architecture that should not be
ported. The [X2 documentation comparison](docs/designs/x2-documentation-comparison.md)
records documentation practices adopted for Pon; the current
[value-representation](docs/contracts/value-representation.md) and
[JIT-tiering/OSR](docs/contracts/jit-tiering.md) contracts capture the
implemented runtime boundaries.

## Workspace

| Crate | Role |
| --- | --- |
| `pon-ir` | ruff-based frontend: parse Python 3.14, lower to the shared PON IR |
| `pon-codegen` | IR → Cranelift CLIF, shared by every backend and tier |
| `pon-jit` | in-process compilation, tiering, inline caches, OSR, background compile |
| `pon-aot` | `cranelift-object` backend: object files and linked native executables |
| `pon-runtime` | object model, builtins, stdlib native modules, the `pon_*` helper ABI |
| `pon-gc` | Green Tea garbage collector |
| `pon-abi` | ABI types shared between codegen and runtime |
| `pon` | the `pon` binary: `run`/`build`/`repl` entry points + package manager (index client, resolver, wheel/sdist install) |
| `pon-conformance` | differential conformance suites, fuzzing, benchmarks, floor ratchets |

All dependencies are declared once in the root `Cargo.toml` under `[workspace.dependencies]`; member crates only inherit (see [`AGENTS.md`](AGENTS.md)).

## Conformance & testing

The correctness contract is differential: a corpus module passes only if `pon` produces **byte-identical output** to stable CPython 3.14.x (`TZ=UTC`, `PYTHONHASHSEED=0`) against the vendored v3.14.0 corpus. Reports record the actual interpreter patch version separately from the source tag; floors declare the `3.14` runtime line. Passing sets are ratcheted into committed floor files, and CI fails on any regression below the floor.

| Suite | What it measures | Committed floor |
| --- | --- | --- |
| `cpython` | corpus modules, JIT, byte-exact vs CPython 3.14 | 244 modules ([`conformance-floor.json`](conformance-floor.json)) |
| `aot-parity` | same corpus compiled AoT and executed as native binaries | 233 modules ([`aot-parity-floor.json`](aot-parity-floor.json)) |
| `cpython-full` | CPython's own test suite (`Lib/test`), run under pon | 34 modules ([`conformance-full-floor.json`](conformance-full-floor.json)) |
| `fuzz` | differential fuzzing vs CPython; must stay at zero divergences | — |
| `ft-stress` | no-GIL/threading stress in the default runtime | — |

The [full-suite baseline and failure analysis](docs/cpython-baseline.md) explains how to reproduce the 749-module run. CI publishes the raw scoreboard and a summary of recurring exceptions.

Property tests ([proptest](https://docs.rs/proptest)) check the collector, dicts, sets, integers, slices and `marshal` against simple models with random input. The gate uses a fixed seed, `cargo test` a new one each time. A failing case is saved in `proptest-regressions/` and tried again from then on: commit it with the fix. A panic inside the runtime can abort the process before that, so choose the seed yourself when you try many cases:

```sh
PROPTEST_CASES=20000 PROPTEST_RNG_SEED=42 cargo test -p pon-gc -p pon-runtime --lib -- properties marshal
```

[`scripts/properties`](scripts/properties/test_against_cpython.py) runs random programs in pon and CPython 3.14 with [Hypothesis](https://hypothesis.readthedocs.io), which shrinks those that differ:

```sh
python3.14 -m pip install hypothesis
cargo build -p pon
PON=target/debug/pon python3.14 scripts/properties/test_against_cpython.py
```

The standing gate is `scripts/gate.sh`; only its output counts as a gate claim:

```sh
bash scripts/gate.sh fast    # build + workspace tests + conformance floor + AoT floor + ft-stress
bash scripts/gate.sh full    # + cpython-full, bench, tier0-only diff, fuzz, package-manager E2E

# Individual meters
cargo run -q -p pon-conformance -- --suite cpython --check-floor
cargo run -q -p pon-conformance -- --mode aot --suite aot-parity --check-floor
cargo run -q -p pon-conformance -- --suite cpython --modules <file.py>      # one module, differential
cargo run -q -p pon-conformance -- --suite fuzz --seed 42 --count 200 --jobs 8
```

Corpus files are immutable once landed: new coverage is a new module, verified byte-identical against `python3.14` before it enters the manifest. Divergences that are CPython's problem (not pon's) are recorded in [`pon-conformance/divergence-ledger.toml`](pon-conformance/divergence-ledger.toml) rather than papered over.

## Package manager

`pon` includes a uv-style package manager built on `pubgrub` resolution and the standard `pyproject.toml`, targeting the PyPI simple index, wheels, sdists, editable installs, and VCS requirements. Its `run` command executes through the same runtime path as direct script dispatch while adding managed import roots. It is under active development and not yet integrated into the runtime gates.

```
pon init | add | remove | install | lock | run | list | freeze | show | download | check | cache | env
```

## Pinned toolchain

These pins are settled workspace-wide and enforced by `Cargo.lock` / `rust-toolchain.toml`; do not drift them casually.

| Component | Pin |
| --- | --- |
| Toolchain | `nightly-2026-04-29` (`rust-toolchain.toml`) |
| MSRV | `rust-version = "1.94.0"`, edition 2024 |
| Parser | ruff git tag `0.14.0`, `PythonVersion::PY314` |
| Backend | all `cranelift-*` crates `=0.133.1`, lockstep |
| Bignum | `num-bigint 0.4.6` behind `PyLong` |
| CLIF flags | `preserve_frame_pointers=true`; `is_pic=false` JIT / `is_pic=true` AoT |
| Reference | CPython stable 3.14.x; vendored sources pinned to v3.14.0 in `pon-conformance/vendor/cpython-3.14/REVISION` |

## Status

What is verified today (all behind ratcheted, CI-checked floors):

- `pon run` and `pon build` work end to end; the quickstart above is a smoke-tested example.
- The curated floors protect 244 JIT modules and 233 AoT modules against regressions.
- The perf substrate is in place: background compilation, OSR, inline caches, type feedback.

What is explicitly **not** done yet — this is the active roadmap, in order:

For the scoped evaluation of X2 transfer ideas and other runtime technology
candidates, see the [runtime-evolution project plan](docs/ways-of-work/plan/runtime-evolution/project-plan.md)
and [research disposition](docs/designs/runtime-research-roadmap.md), including
the [X2 roadmap assessment](docs/designs/x2-roadmap-assessment.md). These
documents do not replace the priorities below or imply that candidate
dependencies have been adopted.

1. **CPython test suite** (`cpython-full`): the standing grind; failures are clustered and burned down per wave.
2. **Stdlib build-out**: `_io`/`os`, `math`/`struct`/`random`, `collections`/`itertools`/`json`, `datetime`, `importlib` parity — each lands as a native module plus a differential corpus module.
3. **Performance ratchets**: tagged small-int flip, TLAB allocation, dict fast paths, float unboxing, call/attribute specialization, generator tiering — toward the ≥5× CPython geomean target (numerics ≥20×).
4. **AoT parity growth** toward the full corpus, plus single-binary product polish.
5. **No-GIL/free-threaded runtime hardening**: thread/GC/signal stress is now on the default runtime path, with remaining gaps tracked by the ratcheted suites.

Known gaps at the language level are burned down through the ratcheted floors above — the committed floor files, not this README, are the authoritative compatibility baseline.
