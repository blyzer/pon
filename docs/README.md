# pon documentation

This index separates implementation maps from decisions, contracts, and
proposed work. Use this authority order when records disagree:

1. The pinned CPython oracle defines Python behavior for the selected version;
   Pon's conformance contracts name the version and environment.
2. Rust source and checked-in headers define what is implemented; executed
   tests and committed floor files define only the behavior they cover.
3. Accepted ADRs record durable architecture; retrospective ADRs do not
   reconstruct undocumented author intent.
4. Contracts state current interfaces and invariants. A code/contract mismatch
   requires reconciliation, not an assumption that either artifact is current.
5. Designs and assessments explain implementation seams or proposals; they do
   not establish support or compatibility by themselves.
6. The README and project plans prioritize work but do not override the tested
   floors or convert research into a shipped feature.

## Architecture

- [Codebase guide](codebase/README.md) — workspace map, source landmarks, and
  diagrams of the existing compiler/runtime.
- [Architecture decisions](adr/README.md) — accepted compatibility boundaries
  and their rationale, with ADR authoring and retrospective-record rules.
- [Designs](designs/) — implementation-oriented proposals and comparative
  assessments.
- [Verification study](verification/README.md) — proposed checks for the
  runtime, their measured cost, known defects, and the work that follows.
- [Contracts](contracts/) — current public and runtime-facing contracts.
- [Native OS/POSIX contract](contracts/native-os-posix.md) and
  [implementation map](designs/native-os-posix.md) — host filesystem/process
  behavior, capability reporting, and platform-specific qualification limits.
- [Code-change audit](codebase/branch-change-audit.md) — source changes in
  this branch versus the checked-in upstream baseline and their documentation
  disposition.
- [Historical code-change map](codebase/historical-change-map.md) — upstream
  and branch implementation history grouped into ADRs, designs, and contracts.

## Planned work

- [Native-extension compatibility project plan](ways-of-work/plan/native-extension-compatibility/project-plan.md)
  — prioritized implementation features, dependencies, and acceptance gates.
- [Issue checklist](ways-of-work/plan/native-extension-compatibility/issues-checklist.md)
  — proposed stories, enablers, and tests; no external issues are created by
  this document.
- [Runtime-evolution project plan](ways-of-work/plan/runtime-evolution/project-plan.md)
  — parent roadmap connecting the active README priorities with X2 transfer
  research and Pon-specific technology candidates.
- [Runtime-evolution issue checklist](ways-of-work/plan/runtime-evolution/issues-checklist.md)
  — staged acceptance work, including conditional and deferred investigations.
- [Runtime research disposition](designs/runtime-research-roadmap.md)
  — explains which scanned technologies belong in Pon, require evidence, or
  should remain in OMP2's roadmap.
- [X2 roadmap assessment](designs/x2-roadmap-assessment.md)
  — maps X2's actual roadmap and design work to Pon-specific candidates,
  non-transfers, and acceptance gates.
- [X2 documentation comparison](designs/x2-documentation-comparison.md)
  — compares X2's ADR/design/contract/roadmap practices with Pon and records
  the adopted documentation improvements.
- [Value representation contract](contracts/value-representation.md) and
  [JIT-tiering contract](contracts/jit-tiering.md) — current tagged-value and
  tier-up/OSR invariants.
