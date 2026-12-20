# Project plan: evidence-driven Pon runtime evolution

## Project overview

**Feature summary:** Advance Pon's native Python runtime and package ecosystem
through the active README roadmap, while evaluating selected X2 techniques and
third-party technologies through Pon-specific correctness and measurement
gates. This plan is a parent roadmap; it does not mark proposals as
implemented.

**Business value:** Improve Python conformance, standalone AoT usefulness,
runtime performance, and qualified native-package coverage without importing
X2's VM architecture or coupling Pon's core object model to CPython's ABI.

**Architecture references:**
[Pon README roadmap](../../../../README.md#status),
[X2 transfer assessment](../../../designs/x2-transfer-assessment.md),
[X2 roadmap assessment](../../../designs/x2-roadmap-assessment.md),
[X2 documentation comparison](../../../designs/x2-documentation-comparison.md),
[runtime research disposition](../../../designs/runtime-research-roadmap.md),
[compiler/runtime implementation map](../../../designs/compiler-runtime-implementation.md),
[extension compatibility subplan](../native-extension-compatibility/project-plan.md).

## Success criteria

- The README's CPython full-suite, standard-library, performance, AoT, and
  no-GIL work remains the authoritative product sequence, with floors and
  claims sourced from checked-in gates.
- Every adopted optimization preserves the affected CPython-observable
  behavior across applicable JIT and AoT paths and demonstrates repeatable
  improvement against a recorded baseline.
- Every native package claim identifies its exact version, Pon build/API,
  platform, build route, test evidence, and unsupported capabilities.
- New dependencies are justified by a measured requirement, compatible with
  the pinned toolchain and supported targets, and not added solely because
  they appeared in the research scan.
- X2's transferable optimization and compatibility practices are adapted to
  Pon IR/runtime contracts; X2-specific bytecode, VM, value layout, and GIL
  assumptions are not ported by default.
- X2's explicit roadmap work is treated as comparative evidence: only named
  Pon gaps with measured value enter implementation, and X2-specific or
  semantics-changing choices remain deferred or rejected.
- Durable runtime choices are linked from ADRs to current contracts and
  source-oriented designs; research and retrospective records must not imply
  unverified upstream intent or compatibility.
- OMP2-only infrastructure remains outside Pon's runtime scope and is assessed
  in OMP2's own provider/architecture plans.

## Scope and guardrails

**In scope:** The README roadmap; comparative screening of X2 roadmap ideas;
X2-inspired allocation-elimination research; native extension qualification;
conditional `_decimal`/`mpdecimal` work; benchmark instrumentation;
profile-driven internal data-layout/allocator experiments; and conditional
async/linker prototypes.

**Out of scope unless a separate decision is made:** A wholesale NaN-boxing
migration; X2's register-bytecode interpreter or JavaScript/TypeScript runtime;
full CPython ABI or blanket `abi3` support; replacing Python containers or
Pon's GC with third-party crates; an unmeasured event-loop rewrite; production
adoption of `xold`; and OMP2's semantic search, context compression, local ML,
workflow, virtualization, or durable-agent infrastructure.

The existing
[native-extension compatibility plan](../native-extension-compatibility/project-plan.md)
is the detailed child plan for C API/HPy/package work. This parent plan does
not duplicate its ABI inventory or package-level tests.

## Work-item hierarchy

```mermaid
graph TD
    E[Epic: Evidence-driven Pon runtime evolution] --> F1[Feature: Complete correctness and stdlib roadmap]
    E --> F2[Feature: Land measured native performance ratchets]
    E --> F3[Feature: Qualify native package capabilities]
    E --> F4[Enabler: Screen X2 roadmap candidates for Pon gaps]
    E --> F5[Enabler: Research allocation elimination and value fast paths]
    E --> F6[Enabler: Evaluate stdlib decimal implementation]
    E --> F7[Enabler: Profile internal data structures and allocation]
    E --> F8[Conditional: Prototype native async or AoT linker alternatives]
    F1 --> T1[Test: Differential JIT/AoT and full-suite floors]
    F2 --> T2[Test: Baseline, semantics, and repeatable benchmarks]
    F3 --> T3[Test: Pon-built extension and package corpus]
    F4 --> T4[Test: Candidate disposition and source evidence]
    F5 --> T5[Test: Escape, materialization, roots, and fallback]
    F6 --> T6[Test: Decimal context and CPython parity]
    F7 --> T7[Test: Current implementation versus candidate crates]
```

## Priorities, milestones, and dependencies

| Priority / milestone | Work | Value | Initial size | Depends on / exit gate |
| --- | --- | --- | --- | --- |
| P1 — Correctness baseline | Continue `cpython-full`, stdlib build-out, AoT parity, and no-GIL hardening already listed in the README. | High | XL, ongoing | Ratcheted gates; keep exact current results and remaining failures visible. |
| P1 — Existing performance roadmap | Complete and measure tagged integers, TLAB, dict fast paths, float unboxing, call/attribute specialization, and generator tiering in README order. | High | XL, ongoing | Baseline workloads plus differential JIT/AoT evidence for each change. |
| P1 — Package qualification | Execute the linked native-extension plan against actual OMP2 Python dependencies; keep CPython ABI work conditional. | High | L | Real package demand, stable Pon build identity, C API/loader tests. |
| P2 — X2 roadmap candidate screening | Use the linked assessment to select or reject Pon-specific probes; prioritize cold/warm native-library evidence and profile-gated native-call or tuple-local experiments. | Medium | M | Named Pon gap, checked implementation status, semantic contract, and benchmark/test gate before implementation. |
| P1 — Documentation synchronization | Maintain focused ADRs for durable choices, source-linked contracts for current invariants, and designs that distinguish implementation facts from research. | High | S, ongoing | Cross-links resolve; implementation claims name source/tests; no proposal is presented as shipped behavior. |
| P2 — Allocation elimination | Prototype analysis-only escape/materialization for a single typed-region pattern; enable only with correctness and measured benefit. | Medium-high | L | Typed-region baseline, GC/root invariants, fallback semantics, conformance. |
| P2 — Decimal gap | Evaluate `mpdecimal` or another implementation for `_decimal` only after a concrete conformance/package requirement is selected. | Medium-high | M | Semantics and dependency audit; CPython differential tests and target builds. |
| P2 — Runtime measurement and internal layout | Add or improve benchmark/GC reporting; compare `layout`, `stack-allocator`, `hashbrown`, bitsets, and SoA only for profiled Rust-side hotspots. | Medium | M | Reproducible baseline and a named hotspot; no Python-visible semantic change. |
| P3 — Async driver | Compare a bounded `Mio`/`Tokio` prototype with current behavior if native event-loop cost is demonstrated. | Conditional | L | Explicit asyncio semantics and measurable bottleneck. |
| P3 — AoT linker | Compare `xold` with supported system linkers only if linking is a demonstrated bottleneck or portability gap. | Conditional | M | Representative artifacts, target support, correctness, and maintenance review. |
| Deferred — NaN boxing / CPython ABI | No implementation commitment. Reopen through a separate ADR only when package demand or measured object cost justifies cross-cutting change. | Conditional | XL/XXL | New evidence, migration design, negative compatibility tests, and approved decision. |

The README gates and the extension child plan are prerequisites for optimization
claims. Decimal, internal data-layout, async, and linker investigations are
separable workstreams; none should block language conformance or be treated as
an approved dependency adoption.

## Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| A candidate list becomes an unbounded implementation backlog | Keep candidate dispositions and require a named issue, owner, demand, and gate before adoption. |
| An optimization passes a microbenchmark but breaks Python identity or GC | Add differential tests for observable semantics, roots, fallback, JIT, and AoT before enabling it. |
| Runtime architecture is distorted to match X2 | Reuse verification methods and selected algorithms only; preserve shared IR, Pon ABI, and AoT direction. |
| PyObject is mistaken for CPython ABI compatibility | Keep object/API/ABI/behavior claims separate; require extension and package evidence. |
| A Rust crate increases toolchain or portability burden without value | Check pinned Rust/MSRV, licenses, target support, maintenance, and repeatable benefit before adding it. |
| OMP2-only tooling leaks into Pon scope | Route OMP2 orchestration, context/search, ML, and isolation technologies to OMP2 plans. |
| Performance claims compare incomparable runs | Record commit, toolchain, hardware, target, workload, build mode, warmup, metrics, and command. |

## Definition of done

- The active README roadmap and its verified floors remain accurate.
- Every completed work item has acceptance evidence appropriate to its scope;
  research-only items can close as explicitly adopted, deferred, or rejected.
- Semantic/compiler/runtime changes pass applicable differential and JIT/AoT
  gates; extension changes also pass loader, GC, threading, and package tests.
- Performance reports compare against a reproducible baseline and state
  limitations; estimates are never presented as measured results.
- ADRs record durable decisions, contracts describe current guarantees, and
  the research assessment and this plan distinguish proposals from shipped
  behavior.
