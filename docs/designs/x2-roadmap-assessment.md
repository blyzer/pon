# X2 roadmap assessment for Pon

Status: comparative research, not an implementation commitment or a report of
Pon benchmark results. The active sequence in the [Pon README](../../README.md#status)
remains authoritative. This assessment uses X2's checked-in roadmap, design,
and ADR documents as source material; it does not treat an X2 feature or target
as a Pon requirement.

## Source review and limits

The inspected X2 sources include:

- `x2/docs/roadmap/stdlib-in-rust.md`: a measurement-based, phased plan for
  standard-library ports, cold-code costs, native calls, and I/O. Its P0 gates
  include clean benchmark environments, cold-import and per-call rows,
  CPython's test suite, and surface comparisons with native ports enabled and
  disabled.
- `x2/docs/roadmap/bun-compat.md`: a separate Bun/JavaScript compatibility
  roadmap with inventory-based coverage, upstream tests, namespace gates, and
  JIT-visible native signatures. The JavaScript/Bun feature scope is not a Pon
  runtime objective.
- X2 design notes `x2/docs/design/{typed-storage,sinking-across-links,annotation-fast-paths,numba}.md`,
  plus ADRs 0080, 0184, 0214, and 0229.
- X2's C API, wheel-admission, and threading decisions, including ADRs 0056,
  0078, 0123, 0172, and 0177.

In the inspected X2 checkout, `x2/README.md` links to `TODO.md`, but that file
is absent. The conclusions below therefore rely on the available source
documents rather than that missing link. X2 evolves quickly; recheck source
and implementation status before turning a candidate into work.

## Roadmap-to-Pon disposition

| X2 roadmap item or lesson | X2 status / architectural dependency | Pon disposition | Evidence gate for Pon |
| --- | --- | --- | --- |
| Standard-library work planned from measured import and call costs | X2's roadmap ranks work by measured workloads and separates cold import, first call, warm call, and steady-state behavior. | **Adopt the method.** Use Pon's CPython full-suite failures and real package demand to select modules; retain Pon's native-module and shared-IR architecture. Check whether the existing gates already expose import/surface costs before adding new instrumentation. | Pinned CPython comparison; module API/surface and import behavior; cold and warm timings in a clean environment; JIT/AoT coverage where applicable. |
| Surface and fallback gates for native library ports | X2 tests its owned/native modules against the reference implementation and gates native leaves off so fallback behavior remains observable. | **Adapt the gate, not X2's porting objective.** For Pon modules, test the observable Python surface and ensure a native fast path does not hide a missing or incorrect fallback. Do not promise to port most of Python's standard library to Rust. | Differential tests for names, signatures, errors, mutation, subclass overrides, imports, and representative fallback/native paths. |
| Typed/effect-declared native calls (`NativeSig`, ADR 0184; roadmap P4) | X2 uses declared argument/result kinds and effects to make selected native calls visible to its tracing JIT. This design is coupled to X2's trace recorder and tiers. | **Conditional research.** Inspect Pon's hot runtime-helper/native-call boundaries only if profiling shows opaque calls blocking useful Cranelift optimization. Define any effect description in Pon IR/runtime terms; do not import X2's type or effect contract verbatim. | Demonstrate a hot call path and baseline; test allocation, mutation, callbacks, exceptions, and GC effects; compare generated code and performance; preserve baseline/JIT/AoT equivalence. |
| Scalar replacement of function-local tuples (ADR 0229) | Implemented in X2 for tightly constrained local tuple assignments, fixed-arity unpacking, and literal-index reads. X2 documents that frame-local introspection reconstructs a fresh tuple, so identity is not preserved across those introspection reads. | **Research only; do not copy the identity trade-off.** A Pon source-to-IR optimization is conceivable, but only where it preserves CPython-visible identity, locals, tracing/debugging, exception, and generator behavior. | First find a representative Pon workload; prove identity/aliasing and frame-introspection parity against pinned CPython in both JIT and AoT; measure allocation and runtime impact. Reject or defer if required semantics cannot be retained. |
| Allocation sinking across trace links | X2's `sinking-across-links.md` is explicitly a scheduling/design note, not implemented; its proposal depends on trace links, snapshots, side traces, and virtual entry shapes. | **Do not port the trace algorithm.** Pon has shared PON IR and typed optimization regions rather than X2's tracing-JIT snapshot/link model. Keep Pon's narrower escape/materialization investigation separate and within Pon's control-flow and GC-root model. | A Pon-specific analysis-only prototype, explicit escape/materialization invariants, fallback correctness, GC roots, differential JIT/AoT tests, and repeatable allocation/GC benefit. |
| Typed list or instance-slot storage (ADR 0080) | X2 rejected these options because its NaN-boxed list/slot values were already unboxed and measured gains were small; the decision is representation-specific. | **Do not transfer X2's rejection as Pon's answer.** Pon's object/value boundary differs. Continue the existing Pon float-unboxing roadmap first; consider typed containers only if measurements show material boxed-float or access costs that unboxing cannot address. | Pon-specific memory, GC, and throughput measurements plus compatibility analysis for aliasing, mutation, iteration, slicing, C API access, and GC tracing. |
| Annotation-selected numeric fast paths | X2's design study rejected a narrow annotation hint after measurement because its default tracing JIT already produced the same result. Python annotations are not runtime type guarantees. | **No default adoption.** Pon already has runtime type feedback and guarded specialization. Never use annotations as proof of a runtime type; reconsider only for a measured case not served by existing feedback. | Whole-workload comparison with hints on/off and runtime-profile specialization, including shadowed annotations, subclasses, guard failure, and JIT/AoT parity. |
| Native-extension ABI qualification | X2's C API work uses detailed symbol/layout/loader tests and explicitly separates stable-ABI wheels from full CPython binaries. | **Adopt the qualification discipline; retain Pon's separate ABI.** The current Pon C API contract, compatibility ADR, and extension plan already establish this direction; this assessment adds no binary compatibility claim. | Exact extension build/runtime identity, loader rejection tests, ownership and GC tests, platform-specific package tests, and a named package corpus. See the [Pon C API contract](../contracts/capi.md) and [extension plan](../ways-of-work/plan/native-extension-compatibility/project-plan.md). |
| Free-threading stages | X2's roadmap describes a GIL-based default plus a staged free-threaded build variant, with costs isolated by build configuration. | **Adopt staged evidence and risk accounting only.** Pon's product direction is a no-GIL default path, so X2's GIL/variant architecture is not a transfer target. Continue Pon's existing no-GIL hardening and GC/thread contracts. | Pon thread/GC/signal stress gates, race-focused tests, and single-thread/multithread measurements for each change. |
| Bun namespace coverage and Node-API | X2's Bun roadmap is for a JavaScript/TypeScript runtime and an OMP compatibility target. | **Out of Pon scope.** It does not justify adding a JavaScript runtime or Node-API to Pon; any OMP provider decision belongs to OMP2's runtime-provider architecture. | Reopen only through an OMP2 decision that changes its language/provider requirements, not through Pon's runtime roadmap. |
| CPython bytecode twins for Numba | X2 added a separate CPython bytecode-emission compatibility path for a named consumer despite its own code-object architecture. | **Do not add a second Pon backend by default.** Pon's shared IR/native compilation path has no demonstrated need for CPython bytecode. Consider a separate adapter only for a named package that demonstrably requires it. | Package demand, bounded adapter design, bytecode-version contract, and upstream package tests; no weakening of Pon's normal code-object/runtime contract. |

## What should enter Pon's roadmap

The useful near-term transfer is primarily **engineering discipline**, not a
new runtime architecture:

1. Keep Pon's current correctness, stdlib, performance, AoT, and no-GIL order
   intact. Use X2's clean-environment, cold-versus-warm, and native-surface
   measurements as a checklist when improving Pon's own gates.
2. Select optimization work from Pon profiles. The initial X2-inspired
   optimization candidate remains a narrow, analysis-first escape/materialization
   study in typed regions; local tuple scalar replacement is a separate
   hypothesis and must preserve CPython introspection and identity semantics.
3. Treat effect-declared native calls and typed storage as conditional research,
   not commitments. Establish a Pon-specific hotspot and contract before adding
   them to an implementation milestone.
4. Route C extension/package qualification through Pon's existing extension
   plan. Keep OMP2-only compatibility, provider, and Bun questions in OMP2.

```mermaid
flowchart LR
    X[X2 roadmap, design, ADR evidence] --> C[Classify: transferable method / candidate / X2-only]
    P[Pon workload, source, and conformance evidence] --> G{Named gap and measurable benefit?}
    C --> G
    G -->|No| D[Defer or reject; keep out of active work]
    G -->|Yes| R[Write Pon-specific design and test gates]
    R --> I[Implement behind existing Pon IR/runtime boundaries]
    I --> V[CPython differential + JIT/AoT + GC/thread checks]
    V --> M[Repeatable benchmark and documented outcome]
    M --> A[ADR for durable decision; update contract only for a new guarantee]
```

This document does not add an ADR because it records alternatives and research
dispositions, not a newly selected runtime behavior. The existing Pon ADRs and
contracts remain the source of accepted decisions and current guarantees; a
future experiment that changes a durable boundary must add or amend those
records before claiming support.

The closest Pon records are [ADR 0001](../adr/0001-extension-compatibility-tiers.md)
for extension compatibility, [ADR 0002](../adr/0002-shared-ir-native-execution.md)
for the shared native execution path, [ADR 0003](../adr/0003-no-gil-gc-coordination.md)
for no-GIL/GC coordination, [ADR 0004](../adr/0004-ratcheted-differential-conformance.md)
for differential evidence, [ADR 0005](../adr/0005-tagged-immediate-integers.md)
for tagged values, and [ADR 0006](../adr/0006-feedback-driven-tiering-and-osr.md)
for tier-up/OSR. Current implementation guarantees remain in the
[C API](../contracts/capi.md), [runtime ABI](../contracts/runtime-abi.md),
[GC/threading](../contracts/gc-threading.md), and [AoT](../contracts/aot.md)
contracts.

## Relationship to Pon documentation

- [X2 documentation comparison](x2-documentation-comparison.md): compares the
  documentation practices of X2 and Pon and records the Pon-specific changes
  adopted without importing X2's runtime architecture.
- [X2 transfer assessment](x2-transfer-assessment.md): focused comparison of
  architecture and selected optimization/extension practices.
- [Runtime research disposition](runtime-research-roadmap.md): wider candidate
  scan across Pon and OMP2 technologies.
- [Runtime-evolution plan](../ways-of-work/plan/runtime-evolution/project-plan.md)
  and its [issue checklist](../ways-of-work/plan/runtime-evolution/issues-checklist.md):
  prioritized follow-up, dependencies, and acceptance criteria.
- [Pon ADR index](../adr/README.md) and [contracts index](../contracts/README.md):
  current decisions and guarantees; these are not replaced by this assessment.
