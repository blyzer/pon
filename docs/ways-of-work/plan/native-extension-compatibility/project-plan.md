# Project plan: native-extension compatibility and X2 transfer

## Project overview

**Feature summary:** Make Pon's native-extension capabilities explicit and
testable, retain a clean boundary from CPython's binary ABI, and evaluate
selected X2 optimization ideas in Pon's own IR/codegen. This plan covers
implementation work after the documentation/design baseline; it does not
claim the planned work is implemented.

**Business value:** OMP2 can select a runtime per package capability instead of
assuming Pon can load any CPython wheel. Pon can expand native package coverage
without replacing its object model or undermining standalone AoT.

**Architecture references:**
[ADR 0001](../../../adr/0001-extension-compatibility-tiers.md),
[C API contract](../../../contracts/capi.md),
[extension design](../../../designs/native-extension-compatibility.md),
[X2 transfer assessment](../../../designs/x2-transfer-assessment.md).

## Success criteria

- Every tested dependency is classified as `pure-python`,
  `pon-rebuildable`, `portable-handle`, `cpython-worker-required`, or
  `unsupported`, with package version, target, and evidence recorded.
- No CPython `cp314` or `abi3` binary is reported as Pon-compatible solely
  because it has a suffix Pon currently discovers.
- Pon-built C fixtures validate object/type identity, ownership/pinning, errors,
  initialization, buffer lifetimes, and the no-GIL contract.
- Package admission rejects an incompatible Pon C API version before calling
  extension initialization; error messages explain the supported alternative.
- Any allocation-elimination experiment preserves CPython-observable
  semantics and demonstrates a repeatable allocation/GC or runtime benefit
  without regressing JIT/AoT conformance.
- No performance or package-compatibility claims are based on estimates alone.

## Scope and guardrails

**In scope:** Pon C API contract and versioning, source-rebuilt extension
qualification, package/build identity, loader admission, HPy feasibility, and
a narrowly scoped allocation-elimination experiment inspired by X2.

**Out of scope for the first implementation:** full CPython ABI, general
CPython `abi3` binary loading, blanket NumPy/SciPy/pandas/PyTorch support,
replacing Pon's object model with NaN boxing, adopting X2's bytecode VM, and
embedding CPython in Pon. A CPython subprocess fallback belongs to OMP2's
runtime-provider layer.

## Work-item hierarchy

```mermaid
graph TD
    E[Epic: Evidence-backed extension capabilities] --> F1[Feature: Freeze Pon C API and test contract]
    E --> F2[Feature: Package ABI identity and loader admission]
    E --> F3[Feature: Qualify real dependency packages]
    E --> F4[Feature: Evaluate portable handles / HPy]
    E --> F5[Feature: Evaluate allocation elimination]
    F1 --> T1[Test: layout and API inventory]
    F1 --> T2[Test: ownership, GC, type twins, errors]
    F2 --> EN1[Enabler: versioned Pon ABI/build metadata]
    F2 --> T3[Test: positive/negative loader matrix]
    F3 --> T4[Test: package build and upstream-focused suite]
    F4 --> T5[Test: HPy prototype lifecycle and behavior]
    F5 --> T6[Test: differential semantics and measured benefit]
```

## Features, priorities, and dependencies

| Priority | Feature / enabler | Value | Initial size | Depends on |
| --- | --- | --- | --- | --- |
| P1 | Freeze C API inventory and conformance baseline | High | M | Existing Pon C API fixtures |
| P1 | Define Pon extension identity/version and loader rejection | High | L | C API inventory; packaging design |
| P1 | Qualify a small package set derived from OMP2's actual Python imports | High | L | Stable Pon build identity and API tests |
| P2 | Prototype HPy Universal support | Medium | L | Stable ownership/API contract |
| P2 | Prototype one safe allocation-elimination pattern | Medium | M | Typed-region semantics and benchmark baseline |
| Deferred | CPython Limited-API binary support | Conditional | XL | Real package demand, separate ABI decision, symbol/layout feasibility |
| Out of scope | Full CPython binary ABI in Pon's core | Low for current goal | XXL | Revisit only if process isolation is unacceptable |

The C API contract and loader identity are on the critical path. HPy and
allocation elimination can proceed independently after their respective
baselines; neither blocks the other. CPython-worker routing is a consumer of
capability reports, not a dependency on implementing a CPython ABI in Pon.

## Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Suffixes imply more compatibility than exists | Define a Pon-specific build tag and test refusal of CPython binaries before `dlopen`. |
| GC pinning differs from reference counting | Test C-held objects through forced collections, callbacks, and teardown; document conservative `Py_REFCNT`. |
| No-op GIL APIs are mistaken for synchronization | Make the contract explicit and test concurrent calls/GC; do not qualify extensions requiring the GIL as a mutex. |
| A smoke test is generalized to a whole package ecosystem | Require per-package version/target test evidence and report partial support. |
| Optimization changes identity, aliasing, or exception behavior | Start with analysis-only candidates; add materialization and differential tests before enabling codegen. |
| Documentation drifts from implementation | Keep contract links beside source entry points and require ADR/contract updates with ABI changes. |

## Definition of done

- The API inventory and Pon ABI/build identity are reviewable and machine
  testable.
- Positive and negative loader tests cover Pon-built and incompatible
  artifacts, including failure before `PyInit_*`.
- Each package claim is reproducible from a recorded build/test command and
  does not imply support outside tested targets/features.
- JIT, AoT, GC, and no-GIL regression gates pass for implementation changes.
- HPy and optimization work are either supported by evidence or explicitly
  deferred with the blocking gap recorded.
- ADR, contract, design, plan, and source comments agree on current behavior.
