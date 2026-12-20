# Issue checklist: evidence-driven Pon runtime evolution

This checklist is the proposed breakdown from the
[runtime-evolution project plan](project-plan.md). These are not GitHub
issues and have no assignee or schedule. Mark work complete only when its
acceptance evidence exists.

## P1 — Preserve the active correctness and performance roadmap

- [ ] **Story:** Continue CPython full-suite failures in bounded groups and
  advance the committed full-suite floor only with verified results.
- [ ] **Story:** Select standard-library gaps from the differential suite and
  land each with native implementation and corpus coverage as required by the
  README.
- [ ] **Task:** Continue tagged-integer, TLAB, dictionary, float, call/attribute,
  and generator performance work in the existing README order.
- [ ] **Test:** For each affected semantic path, compare baseline/typed JIT and
  AoT against pinned CPython; preserve no-GIL/GC stress where relevant.
- [ ] **Acceptance:** The checked-in floor files and gate output, rather than
  copied module counts or target speedups, support all published claims.

## P1 — Establish reproducible runtime measurements

- [ ] **Enabler:** Record benchmark commit, Rust toolchain, target triple,
  hardware, build mode, workload, warm/cold state, and command.
- [ ] **Test:** Capture compile time, cold startup, steady-state runtime, peak
  RSS, allocation/GC activity, and useful latency percentiles for representative
  JIT/AoT workloads.
- [ ] **Task:** Compare a lightweight histogram/reporting approach, including
  `HdrHistogram`, before adding a new dependency.
- [ ] **Acceptance:** A second run can reproduce the baseline within documented
  variance; benchmark estimates are not described as measured results.

## P1 — Qualify native extension and package demand

- [ ] **Prerequisite:** Use the detailed
  [native-extension compatibility checklist](../native-extension-compatibility/issues-checklist.md)
  for Pon C API inventory, build identity, loader admission, HPy, and package
  qualification.
- [ ] **Story:** Build the initial package corpus from actual OMP2 Python
  dependencies and record per-package native dependencies and unsupported
  behavior.
- [ ] **Task:** Evaluate one minimal PyO3/Maturin-built extension only if it is
  representative of the selected package corpus.
- [ ] **Acceptance:** Distinguish Pon-rebuilt source, HPy, CPython-worker, and
  unsupported packages; no `abi3` or full-ABI claim follows from `PyObject`
  alone.

## P2 — Evaluate X2-inspired allocation elimination

- [ ] **Enabler:** Choose one typed-region tuple or temporary-object case and
  describe escape, alias, identity, materialization, and fallback conditions in
  PON IR terms.
- [ ] **Task:** Implement analysis-only candidate reporting before code removal.
- [ ] **Test:** Cover mutation, aliasing, identity, exceptions, callbacks,
  iteration, fallback, GC roots, and differential JIT/AoT behavior.
- [ ] **Test:** Compare allocation count, GC work, peak RSS, compile time, and
  runtime on representative workloads.
- [ ] **Acceptance:** Enable only if all semantic gates pass and benefit is
  repeatable; otherwise retain the report/research or record a deferral.

## P2 — Screen X2 roadmap candidates for Pon

- [ ] **Enabler:** Review the checked-in X2 roadmap/design sources listed in the
  [X2 roadmap assessment](../../../designs/x2-roadmap-assessment.md); verify
  each candidate's current X2 status instead of relying on README summaries.
- [ ] **Task:** Check whether Pon's existing standard-library gates need X2-style
  clean-environment, cold/warm import, or native-surface measurements; add only
  measurements that fill a demonstrated gap.
- [ ] **Task:** Profile Pon native/runtime helper calls and local temporary
  tuples; investigate effect-declared calls or scalar replacement only when a
  representative hotspot exists.
- [ ] **Test:** For tuple-local experiments, preserve CPython identity,
  introspection, aliasing, exception, generator, and fallback behavior across
  JIT and AoT. Do not copy X2's documented tuple-identity trade-off.
- [ ] **Acceptance:** Record each candidate as adopted for a bounded experiment,
  deferred, or rejected with Pon evidence. X2-only Bun work, bytecode twins,
  typed-storage decisions, and trace-link algorithms do not enter Pon by
  analogy alone.

## P1 — Keep runtime documentation source-grounded

- [x] **Audit:** Compare X2's ADR, design, contract, and roadmap conventions
  with Pon's documentation and record what transfers in the
  [documentation comparison](../../../designs/x2-documentation-comparison.md).
- [x] **Current behavior:** Add retrospective ADRs and current contracts for
  tagged immediate integers and JIT tier-up/OSR; add the source-oriented
  [tier-up/OSR lifecycle design](../../../designs/jit-tiering-osr.md).
- [x] **Navigation:** Link the records from Pon's ADR, design, contract, and
  documentation indexes and from the runtime-evolution plan.
- [ ] **Ongoing acceptance:** For future changes, update the affected contract
  and source map with the implementation; record durable boundary changes in
  an ADR before landing them, and keep measured claims tied to reproducible
  gates.

## P2 — Evaluate `_decimal` implementation options

- [ ] **Enabler:** Confirm the gap using CPython-full results and selected
  package requirements; inspect `mpdecimal` source, license, maintenance,
  supported targets, and Rust-toolchain compatibility.
- [ ] **Design:** Specify how decimal values, contexts, rounding, traps,
  exceptions, conversions, and formatting map into Pon's object/runtime model.
- [ ] **Test:** Compare arithmetic and context behavior against pinned CPython,
  including boundary and error cases, then exercise JIT/AoT import paths.
- [ ] **Acceptance:** Decide to integrate, use an alternative, or defer with the
  exact compatibility gap recorded; do not infer support from crate tests.

## P2 — Profile internal data layout and allocation alternatives

- [ ] **Enabler:** Identify a measured hotspot in compiler IR, GC metadata,
  caches, or temporary Rust-side compilation data.
- [ ] **Task:** Compare current structures with only relevant candidates among
  `layout`/SoA, `stack-allocator`, `hashbrown`, and compact bitsets; do not apply
  these to Python-visible containers by default.
- [ ] **Test:** Measure representative workloads and check toolchain/MSRV,
  licensing, platform support, maintenance, and memory safety constraints.
- [ ] **Acceptance:** Keep the existing implementation unless a candidate gives
  a repeatable, workload-relevant improvement without semantic or portability
  regressions.

## P2 — Evaluate static-analysis support only for a named compiler gap

- [ ] **Enabler:** Identify a concrete gap in Pon's existing type inference,
  symbol resolution, or reachability analysis before evaluating `ty` or a
  similar external analyzer.
- [ ] **Design:** Define the integration as offline analysis/advice unless a
  runtime contract explicitly requires otherwise; Python annotations must not
  be treated as proof of runtime types.
- [ ] **Test:** Compare analyzer findings with Pon's current analysis and ensure
  any resulting optimization still has runtime guards, fallback behavior, and
  CPython differential coverage.
- [ ] **Acceptance:** Adopt only if it improves a measured compiler workflow or
  capability without duplicating existing functionality; otherwise defer.

## P3 — Conditional async and AoT-linker prototypes

- [ ] **Gate:** Demonstrate that native event-loop cost or system linking is a
  real bottleneck before prototyping `Mio`/`Tokio` or `xold`.
- [ ] **Design:** For async, specify cancellation, scheduling, context
  variables, selectors, sockets/subprocesses, timers, and shutdown. For linking,
  select representative Pon AoT objects and supported targets.
- [ ] **Test:** Compare the isolated prototype with the current implementation
  for correctness, startup/build time, portability, and maintenance cost.
- [ ] **Acceptance:** Adopt only through a separate design decision; otherwise
  record a measured rejection/deferment and preserve the current path.

## Deferred research decisions

- [ ] Do not migrate Pon to NaN boxing without a value-representation ADR,
  measured workload evidence, and an ABI/GC migration design.
- [ ] Do not promise CPython Limited API/`abi3` or full binary ABI without a
  named package, explicit ABI decision, symbol/layout coverage, loader rules,
  negative tests, and package qualification.
- [ ] Keep RustPython, Monty, Gluon, and `assert-struct` as reference or
  use-case-driven candidates, not default runtime dependencies.
- [ ] Keep Sly, RTK, Smgrep/Jegrep, SQLite vector stores, Candle/FastEmbed,
  Tower, Rivet, AgentOS, and virtualization/KVM in OMP2-specific planning;
  assess `ty` separately only through the gated Pon analysis item above.
