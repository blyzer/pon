# Pon runtime research: candidate disposition

Status: research and planning document. This is not a dependency approval,
implementation claim, benchmark report, or replacement for the active order in
the [README roadmap](../../README.md#status). Source and checked-in tests remain
authoritative for current behavior.

This document combines the Pon-relevant findings from the X2 comparison and
the wider technology scan. It deliberately separates established Pon work,
research candidates, conditional compatibility paths, and technologies that
belong to OMP2 rather than Pon. For a source-by-source review of X2's own
roadmap and design backlog, see the [X2 roadmap assessment](x2-roadmap-assessment.md).

## Current Pon baseline

The README identifies the active work in this order: CPython full-suite
conformance, standard-library implementation, performance ratchets, AoT parity,
and no-GIL hardening. The current performance list already includes tagged
small integers, TLAB allocation, dictionary fast paths, float unboxing,
call/attribute specialization, and generator tiering. Treat those as the
project's existing roadmap, not as findings newly verified by this document.

Pon's distinguishing path is Python source to shared PON IR to native JIT or
AoT code, with the Pon runtime and GC. The X2 comparison therefore contributes
transferable techniques and qualification practices, not an alternative
architecture to merge. In particular, Pon already has a Pon-defined `PyObject`
header and a source-rebuild C API; neither is CPython's object layout or binary
ABI. See [X2 transfer assessment](x2-transfer-assessment.md), [C API
contract](../contracts/capi.md), and the [extension-compatibility
plan](../ways-of-work/plan/native-extension-compatibility/project-plan.md).

## Research and adoption matrix

| Area / candidate | Pon disposition | Evidence gate before implementation or claim |
| --- | --- | --- |
| X2 differential tests, focused ADRs/contracts, ABI refusal behavior | Adopt the engineering method; keep Pon's own semantics and ABI. | Pon-specific fixtures, layout probes, negative loader tests, and package/version/platform evidence. |
| X2 allocation/store sinking; escape analysis; scalar replacement; delayed boxing | Research in PON IR and typed regions; analysis-only first, then a narrowly scoped experiment if safe. | Alias, identity, mutation, exception, callback, fallback, GC-root, JIT/AoT differential tests; repeatable allocation/GC/runtime measurements. |
| Native `f64` unboxing and tagged integer fast paths | Continue the README performance roadmap; optimize locally without changing the universal object ABI first. | Baseline and optimized JIT/AoT parity; representative numeric and object-heavy workloads; compile time and memory measurements. |
| X2 NaN boxing | Do not adopt as a default design. It would cross the value ABI, object dispatch, GC, C API, native modules, and AoT. | Reconsider only after measured value-boxing pressure, a separate representation ADR, and a migration/compatibility plan. |
| `PyObject`, CPython Limited API/`abi3`, proxy objects, full CPython ABI | Keep Pon's custom object contract. Evaluate a handle/proxy or Limited-API route only for a named package that cannot be rebuilt or isolated. A `PyObject` header alone does not provide API, ABI, or behavioral compatibility. | Extension plan's package demand, object identity/lifetime rules, API inventory, ABI handshake, loader rejection matrix, and package tests. Full ABI is not a default target. |
| HPy | Conditional path for new or ported extensions; it does not make existing CPython binaries loadable. | Compare HPy handle lifetime, type/module APIs, GC roots, callbacks, and package availability against the Pon C API before prototyping. |
| PyO3 and Maturin | Qualify a minimal rebuilt Rust extension only when the target package corpus needs it; do not infer compatibility from PyO3 being Rust-based. | Runtime-specific FFI/build configuration, initialization, object conversion, errors, GC/thread behavior, wheel identity, and upstream tests. |
| Rust-backed Python packages such as `pydantic-core`, Polars, safetensors, tokenizers, `orjson`, `tiktoken`, and `jiter` | Package-corpus candidates only; a Rust implementation does not make its PyO3/CPython binding compatible with Pon. Prefer calling a Rust library directly from OMP2 when Python semantics are not needed. | First confirm actual OMP2 dependency demand, then qualify the package's binding/build path and required API. Large C/C++/Fortran stacks such as NumPy, SciPy, pandas, and PyTorch are not initial compatibility promises. |
| `_decimal` / `mpdecimal` | Candidate for the existing standard-library build-out, not an approved dependency. | Audit source/license/maintenance and Rust-toolchain fit; compare decimal context, rounding, traps, exceptions, conversions, and formatting against pinned CPython. Integrate with Pon's object model and ratcheted tests. |
| `num-complex`, `num-rational`, and related numeric crates | Evaluate only for a demonstrated Python `complex` or `fractions` implementation gap; prefer focused crates over an umbrella dependency. | Compare semantics, arbitrary precision, formatting, exceptions, interoperability, toolchain fit, and performance against Pon's existing numeric types and pinned CPython. |
| `ty` and other static semantic-analysis tools | Optional offline analysis/reference candidate for Pon's type-inference and reachability work; do not make annotations runtime guarantees or add it to the execution path by default. | Identify a concrete compiler-analysis gap, compare with Pon's existing inference, and prove any optimization still has runtime guards/fallbacks and CPython differential coverage. |
| `HdrHistogram` | Optional benchmark/test tooling, not runtime functionality. | Adopt only if it improves reproducible latency/GC-pause reporting; keep it out of the default runtime dependency graph where practical. |
| `layout`, `stack-allocator`, `hashbrown`, `bit-vec`, `branches`, SoA layouts | Benchmark candidates for Rust-side IR, compiler, GC metadata, or temporary compilation data. Do not replace Python-visible containers or the GC based on crate descriptions. | Identify a measured hotspot, compare against current/std implementations, check MSRV/toolchain, maintenance and target support, and retain only a reproducible win. |
| Historical collection crates and specialized serialization/container projects | Prefer the standard library or maintained, focused alternatives; treat old structures as design references. | Require a Pon workload and current maintenance/security/toolchain review; avoid adopting obsolete crates such as `hashmap2` or replacing Python container semantics. |
| `Mio` versus `Tokio` native event loop | Deferred architecture investigation; do not replace Python `asyncio` bookkeeping as a crate substitution. | First demonstrate an event-loop bottleneck and define Python cancellation, task ordering, context, selector, socket/subprocess, timer, and shutdown semantics. Prototype behind a narrow boundary. |
| `xold` linker | Experimental only; Cranelift object generation and system linking remain separate concerns. | Compare against supported platform linkers on Pon's real AoT artifacts, including correctness, portability, link time, output, and maintenance cost. No production use based on project claims alone. |
| RustPython, Monty, Gluon, `assert-struct` | Reference or narrowly scoped test-tool candidates, not Pon runtime dependencies or architecture replacements. | A concrete language-semantics, restricted-execution, or test-maintenance use case must justify evaluation. |
| Sly, RTK, Smgrep/Jegrep, SQLite vector stores, Candle/FastEmbed, Tower, Rivet, AgentOS, virtualization/KVM, and OMP context/memory tools | Route to OMP2's own architecture and execution-provider plans; they do not belong in Pon's runtime roadmap. `HdrHistogram` and a narrowly scoped `ty` analysis are the possible shared/relevant exceptions described above. | OMP2 must assess these against its own ADRs, process boundaries, privacy, compatibility, and workload evidence. Do not add them to Pon because they appeared in the same technology scan. |

The matrix is a disposition of candidates, not verification that every named
third-party project currently has the described features or is maintained.
Before a candidate is selected, verify its current source, license, supported
targets, toolchain requirements, and project health.

## Recommended sequence

1. **Finish and preserve the existing correctness baseline.** Continue the
   README's CPython full-suite, standard-library, AoT, and no-GIL work. A green
   floor proves only its listed cases; it does not imply package or ABI
   compatibility.
2. **Measure before optimizing.** Establish reproducible compiler/runtime,
   allocation, GC, startup, and peak-memory baselines before changing object
   representation or adding allocator/data-layout crates. Percentile reporting
   is useful; a new histogram dependency is optional.
3. **Complete the already planned performance ratchets.** Prioritize the
   README's typed integer/float, TLAB, dictionary, call/attribute, and generator
   work with differential JIT/AoT evidence. Treat allocation sinking as a
   distinct research feature, not an assumed Cranelift optimization.
4. **Qualify packages against actual demand.** Use the dedicated
   [native-extension compatibility plan](../ways-of-work/plan/native-extension-compatibility/project-plan.md)
   for Pon-rebuilt C extensions, HPy/PyO3 exploration, and any ABI question.
   Keep CPython-worker routing as an OMP2 consumer decision.
5. **Choose standard-library gaps from conformance evidence.** Evaluate
   `mpdecimal` for `_decimal` only when the CPython suite or target package set
   establishes the need and the implementation can be tested end to end.
6. **Run conditional systems experiments last.** Consider internal collection
   or allocator alternatives, a native async driver, or an AoT linker only
   after profiling identifies a bottleneck and a bounded prototype can compare
   against the current implementation.

## Measurement and acceptance bar

- Record the Pon commit, Rust toolchain, target triple, build mode, workload,
  warm/cold state, and benchmark command for every performance comparison.
- Compare equivalent JIT and AoT executions where relevant; record startup,
  compile time, steady-state throughput, peak RSS, allocation/GC activity, and
  latency distributions rather than relying on one geometric mean.
- Require the relevant CPython differential and JIT/AoT conformance gates for
  semantic/compiler changes. Preserve identity, aliasing, exception, GC-root,
  and no-GIL tests for allocation and runtime-boundary changes.
- Add a dependency only when its role, compatibility, maintenance, licensing,
  target support, and measured value are documented. Do not turn estimates in
  the technology scan into performance claims.

The implementation work items and dependencies are in the
[runtime-evolution project plan](../ways-of-work/plan/runtime-evolution/project-plan.md)
and its [issue checklist](../ways-of-work/plan/runtime-evolution/issues-checklist.md).
