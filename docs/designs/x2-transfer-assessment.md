# X2 ideas transferable to Pon

This assessment separates reusable engineering methods from runtime designs
that depend on X2's architecture. It is grounded in the X2 ADRs/contracts and
Pon's current source tree; it is not a benchmark report or an implementation
claim.

## Transfer matrix

| X2 idea or practice | Decision for Pon | Pon-specific adaptation |
| --- | --- | --- |
| Focused decisions for individual C API semantics (`x2/docs/adr/0050`–`0078`) | Adopt the method | Keep one Pon-level boundary ADR, then add narrow ADRs when an observable Pon C API behavior or binary policy is chosen. Do not copy X2's CPython object layouts. |
| Explicit extension ABI admission and refusal (`x2/docs/adr/0056`, `0078`) | Adopt the method immediately | Distinguish source-rebuilt Pon extensions from CPython binaries; define a Pon tag/handshake and reject unqualified tags before `dlopen`. Current suffix discovery is not an ABI test. |
| Long-form C API contract (`x2/docs/contracts/capi.md`) | Adopt, scoped to Pon | Document object/type mapping, function-table versioning, pinning, error/thread behavior, loader, unsupported APIs, and per-package evidence. This repository now has `docs/contracts/capi.md`. |
| Native-extension conformance fixtures and ABI probes | Adopt | Compile small modules against Pon's own header/bootstrap; use C `sizeof`/`offsetof`, behavior and GC-root assertions. CPython-built binaries are a separate future suite. |
| Allocation and store sinking (`x2/crates/jit/src/opt/sink.rs`) | Evaluate as a compiler optimization, not a port | Explore escape analysis/scalar replacement over PON IR or typed regions, with Cranelift lowering and explicit materialization at observable boundaries. Require a measured allocation/GC win and differential tests. |
| NaN-boxed universal `Value` representation (`x2/docs/contracts/value.md`) | Do not transfer now | Pon uses pointer-shaped `PyObject*` values, tagged small integers, and a custom GC header; changing representation crosses codegen, GC, C API, native objects, and AOT. First measure boxed-float pressure and test local unboxing/escape analysis. |
| Register-bytecode VM, threaded interpreter, template baseline compiler | Do not transfer | Pon's differentiator is one source-to-PON-IR path for JIT and AOT and no bytecode interpreter. X2's tiering mechanics are not a compatible replacement for that design. |
| X2 GIL-oriented C API behavior | Do not transfer as a lock model | Pon's C API reports no-GIL behavior and the `PyGILState_*` facade is not mutual exclusion. Preserve and test that contract; never import assumptions that a GIL call serializes an extension. |
| CPython `abi3` binary qualification | Conditional research only | X2's tests demonstrate how much symbol/layout/header/installer work is required. Pon should undertake this only if actual OMP2 packages need those binaries and after a dedicated ABI decision. |

## Allocation-elimination proposal

X2's sink pass removes allocations and stores when the object does not escape
the recorded trace, then reconstructs values from snapshots on exits. Pon
cannot copy that algorithm mechanically: it has shared PON IR, boxed baseline
execution, typed optimizing regions, and Cranelift output rather than X2's
trace IR and snapshot representation.

An initial Pon experiment should be deliberately narrower:

1. Identify tuple/list/dict or temporary-object patterns in typed regions that
   do not escape into globals, native calls, callbacks, or an exception path.
2. Add an analysis-only pass or report that marks candidates; do not elide
   allocations until escape and materialization rules are testable.
3. Lower safe candidates into scalar/SSA values and materialize at the first
   Python-observable boundary. Ensure all bailout/fallback paths retain a valid
   boxed object and GC roots.
4. Add unit tests for aliasing, identity, mutation, exceptions, container
   iteration, and fallback paths, plus differential JIT/AoT tests against
   CPython.
5. Measure allocation count, GC work, peak RSS, compile time, and runtime on
   representative workloads. Keep the pass disabled if the win is not
   repeatable or semantics are unclear.

This is a research enabler, not an accepted implementation commitment. Pon's
existing unboxed `i64` paths and typed-region lowerer are the natural starting
point; do not assume float unboxing or general object virtualization is already
complete.

## Evidence-first extension compatibility

X2's most valuable contribution to Pon is its testing discipline: a binary
compatibility claim is tied to concrete headers, symbols, loader rules, wheel
tags, target platforms, and package test results. Pon should use the same
discipline with a different ABI:

- **Source rebuild test:** build an extension using `Python.h`,
  `pon_capi_bootstrap.c`, and Pon's argument support; load it through
  `PyPon_SetCapi` and test it.
- **Pon binary identity test:** after ABI tags are defined, prove only modules
  built for the supported Pon ABI are admitted.
- **CPython binary negative test:** verify CPython `cp314` and `abi3` modules
  do not become supported by suffix aliasing or renaming.
- **Package test:** run the chosen package's own relevant tests and compare
  observable behavior to CPython; report unimplemented features and
  platform-specific native dependencies.
- **Memory/thread test:** force GC around C-held references and callbacks, and
  exercise thread behavior without treating GIL APIs as locks.

## Reading list

- X2 `docs/adr/0050-capi-reference-counts-count-c-references-only.md` through
  `docs/adr/0078-capi-stable-abi-binaries.md`: decisions are granular and
  evidence-backed, but many depend on X2's own memory model.
- X2 `docs/contracts/capi.md`: detailed rules for its CPython 3.15 API.
- X2 `crates/jit/src/opt/sink.rs`: trace-specific sinking algorithm.
- Pon `pon-runtime/src/capi/mod.rs`, `twin.rs`, and `include/Python.h`: current
  Pon source-rebuild path.
- Pon `pon-codegen/src/optimizing.rs` and `pon-codegen/src/region.rs`: existing
  typed optimization boundary.
- [Pon native-extension design](native-extension-compatibility.md): proposed
  capability tiers and implementation gates.
- [Runtime research roadmap](runtime-research-roadmap.md): dispositions for
  broader Pon candidates such as decimal support, measurement, data-layout
  experiments, and conditional runtime/linker work. These are not all X2
  features; OMP2-specific systems are routed separately.
- [X2 roadmap assessment](x2-roadmap-assessment.md): maps X2's actual roadmap
  and design documents to Pon-specific transfer candidates, including the
  important distinction between X2's implemented tuple scalar replacement and
  its still-unimplemented cross-link sinking proposal.
