# X2 documentation comparison for Pon

Status: documentation-system audit, not a proposal to reproduce X2's runtime
architecture or document count. Compared the checked-out X2 `docs/adr`,
`docs/design`, `docs/contracts`, and `docs/roadmap` with Pon's documentation as
it stood before this audit on 2026-12-19. Counts are only a rough size signal:
X2 documents both Python and JavaScript/TypeScript, so its larger corpus is
not a quality target.

## Comparison

| Record type | X2 pattern | Pon baseline | Useful Pon improvement |
| --- | --- | --- | --- |
| ADRs | `x2/docs/adr/README.md` defines when a decision is required, a sequential format, and `Context`, `Decision`, and `Evidence`. The index exposes amendments, superseded decisions, rejections, and narrow behavior-level choices. | Before this audit, Pon had four broad ADRs, including clearly labeled retrospective decisions, but its ADR index had no authoring rules or reusable template. | Define decision triggers and a small template; keep ADRs focused on durable boundaries, label retrospective records, and do not infer missing author intent. Record the implemented tagged-value and tiering choices separately from their current contracts. |
| Designs | X2 studies such as `docs/design/typed-storage.md` and `docs/design/jit-study.md` distinguish facts from proposals, cite source/build conditions, quantify alternatives, explain rejected options, and report what was implemented instead. | Pon had current implementation maps and X2 transfer assessments, but no dedicated source-oriented description of the current tier-up/OSR lifecycle. | Label current behavior versus hypotheses, link every claim to its source and test, capture limits and rejected/deferred options, and add an end-to-end tiering/OSR map. |
| Contracts | X2's contract index gives an authority order; subsystem contracts name owning crates, layouts, state transitions, invariants, edge cases, and test/measurement gates. `contracts/jit.md` is an operational contract, not just an architecture summary. | Before this audit, Pon had six contracts that separated current guarantees from non-claims and pointed to source. `gc-threading`, `runtime-abi`, and `aot` were solid boundary documents, but value tags were only summarized under GC/threading and the JIT contract was absent. | Add focused value-representation and JIT-tiering contracts. Keep source as the implementation authority, explicitly state non-guarantees, and require a linked ADR for future durable contract changes. |
| Roadmaps | X2's two roadmaps declare goals, pinned inputs, measured baselines, coverage rules, phased work, and objective completion gates. `bun-compat.md` makes namespace/test completeness measurable; `stdlib-in-rust.md` separates cold import, first call, warm call, and steady-state costs. | Pon's README is the active priority order, while its runtime-evolution plan adds dependencies, evidence gates, and scope guardrails. Its smaller roadmap is appropriate to Pon's present scope. | Preserve the README as priority authority; attach reproducible source/test/benchmark gates to each new milestone and keep OMP2-only work outside Pon. Do not copy X2's Bun namespace gates where no Pon equivalent exists. |

## Gaps in Pon's pre-audit documentation

1. **No ADR authoring contract.** The pre-audit index explained what Pon's
   ADRs are for, but did not state when one is required, how to record
   alternatives or evidence, or how to distinguish a retrospective record
   from recovered author intent. The index now defines these rules.
2. **No dedicated current value representation contract.** `tag.rs` defines a
   pointer-shaped value slot, a signed 63-bit immediate integer range, a
   reserved tag, and helper normalization rules; generated code and the GC
   depend on those details. The current GC/threading contract only summarizes
   the convention. The new value contract records it directly.
3. **No current JIT tier-up/OSR contract or lifecycle design.** The README
   names thresholds only indirectly and the implementation map gives a source
   routing row, while runtime and JIT code implement counters, a queue,
   background compilation, install/fallback states, OSR eligibility, and
   deoptimization backoff. The new JIT contract and lifecycle design map that
   behavior.
4. **No shared document-authority order.** Individual Pon documents identified
   their source of truth, but the documentation index did not explain which
   artifact answers semantic behavior, current implementation, architecture,
   guarantees, and roadmap questions. The docs index now states that order.

The tier-up and tag code comments point at `plans/pon-pin-J05-osr-bg-compile.md`
and `plans/pon-pin-J02-tagged-ints.md`; those paths are not present in the
checked-out repository. The new Pon design and contracts provide in-repository
references for the implemented behavior without claiming those missing plans
were recovered.

## Transfer decisions

### Adopt

- An ADR must precede a durable runtime-contract change; it records context,
  the decision, alternatives, consequences, evidence, and implementation links.
- Contracts describe current, testable invariants and identify owning crates,
  exact source landmarks, negative guarantees, and relevant test gates.
- Designs distinguish observed implementation, proposals, and inference;
  report benchmark environment and commands when making performance claims.
- Roadmap items have a named gap, evidence, dependencies, and a measurable
  acceptance condition. Research may close as adopted, deferred, or rejected.
- Retrospective ADRs describe what the checked-in implementation establishes;
  they do not invent why an upstream author made the choice.

### Do not adopt

- Do not create one ADR for every commit, source file, optimization, or X2
  document. Group changes when they share one durable decision.
- Do not copy X2's interpreter/bytecode/trace-snapshot contracts into Pon's
  shared-IR, Cranelift JIT/AoT architecture.
- Do not promote an X2 measurement, compatibility result, or rejected option
  into a Pon fact without Pon-specific code and evidence.
- Do not make documentation volume a roadmap target. Keep the Pon README and
  its tested floors as the product/status authorities.

## Applied to Pon

This comparison is implemented through:

- [ADR authoring rules and index](../adr/README.md).
- [Tagged immediate integer ADR](../adr/0005-tagged-immediate-integers.md)
  and [value representation contract](../contracts/value-representation.md).
- [Tier-up and OSR ADR](../adr/0006-feedback-driven-tiering-and-osr.md),
  [current JIT-tiering contract](../contracts/jit-tiering.md), and
  [lifecycle design](jit-tiering-osr.md).
- [Pon documentation authority and navigation](../README.md) and the
  [runtime-evolution plan](../ways-of-work/plan/runtime-evolution/project-plan.md).

The [X2 roadmap assessment](x2-roadmap-assessment.md) remains the place for
X2 feature-by-feature adopt/adapt/defer decisions. This document compares the
documentation practices themselves and adds no X2 feature requirement to Pon.
