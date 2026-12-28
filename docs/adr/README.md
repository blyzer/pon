# Architecture decision records

ADRs record durable architectural choices. Implementation details and
compatibility claims belong in the linked contracts and designs; an ADR does
not itself assert that planned work has shipped.

## When and how to write an ADR

Write an ADR before changing a durable runtime boundary, representation,
concurrency policy, compilation mode, package policy, or current contract. Do
not create one per commit or per implementation detail. Group related code
changes under the decision they implement.

Use the next four-digit number and a descriptive hyphenated filename. Include
the following sections; use `Not applicable` only when there is no meaningful
content for that section:

```markdown
# NNNN — Title

- Status: Proposed | Accepted | Rejected | Superseded
- Date: YYYY-MM-DD

## Context
## Decision
## Consequences
## Alternatives considered
## Evidence and implementation map
```

An accepted retrospective ADR records what checked-in code establishes, not
why an upstream author made a choice unless that rationale is evidenced. Mark
it `Accepted (retrospective)` and separate observed facts from inferred
rationale. Link the ADR to the current contract and design; update the contract
when its guarantees change. When replacing a decision, mark the old ADR
superseded and link both records rather than silently rewriting history.

| ADR | Status | Decision |
| --- | --- | --- |
| [0001 — Extension compatibility tiers](0001-extension-compatibility-tiers.md) | Accepted | Keep Pon's object model authoritative; qualify native-extension compatibility by an explicit Pon contract and evidence. |
| [0002 — Shared IR and native execution](0002-shared-ir-native-execution.md) | Accepted, retrospective | Use one PON IR and runtime helper ABI across baseline/optimizing JIT and AoT paths. |
| [0003 — No-GIL GC coordination](0003-no-gil-gc-coordination.md) | Accepted; hardening ongoing | Coordinate runtime threads and collection explicitly rather than relying on a process-wide GIL. |
| [0004 — Ratcheted differential conformance](0004-ratcheted-differential-conformance.md) | Accepted, retrospective | Use pinned CPython differential evidence and separate ratcheted JIT/AoT floors. |
| [0005 — Tagged immediate integers](0005-tagged-immediate-integers.md) | Accepted, retrospective | Keep the signed 63-bit immediate representation within Pon's pointer-shaped value/helper ABI. |
| [0006 — Feedback-driven tiering and OSR](0006-feedback-driven-tiering-and-osr.md) | Accepted, retrospective | Keep runtime-owned tier state and hotness separate from JIT-owned optimization and code lifetime. |
| [0007 — Layered verification](0007-layered-verification.md) | Proposed | Complete the existing checks in five tiers; verification tools stay development-only. |
| [0008 — Collector and memory-safety verification](0008-collector-and-memory-safety-verification.md) | Proposed | Force collections on every pull request, test the shipped collector, and run AddressSanitizer weekly. |
