# Issue checklist: native-extension compatibility and X2 transfer

This checklist is the proposed work breakdown from the
[project plan](project-plan.md). Items are not GitHub issues and have no
assignee or scheduled date. Mark an item complete only with the evidence in
its acceptance criteria.

## P1 — Freeze the current Pon C API contract

- [ ] **Enabler:** Inventory public Pon headers, inline macros, family-table
  fields, bootstrap sources, loader symbols, and current extension suffixes.
- [ ] **Enabler:** Separate `pon-abi` generated-code versioning from the
  `PyPonCapi` table ABI; define an explicit major/minor and backward-compatibility
  rule for external Pon extension builds.
- [ ] **Story:** Publish a machine-readable API/feature inventory so a package
  can declare which Pon C API families it requires.
- [ ] **Test:** Add C `sizeof`/`offsetof` probes for the documented Pon header
  and type structures on every supported target.
- [ ] **Test:** Verify reference pin/unpin, forced GC, type-twin identity,
  borrowed/new references, exception sentinels, callbacks, and multi-phase
  initialization using Pon-built fixtures.
- [ ] **Acceptance:** Contract tests fail on a mismatched header/runtime and
  do not imply CPython layout compatibility.

## P1 — Define package identity and safe loader admission

- [ ] **Enabler:** Define Pon's extension suffix, wheel tag, runtime ABI version,
  and target-triple metadata.
- [ ] **Task:** Make suffix discovery and resolver admission agree with the
  actual Pon ABI; remove or clearly gate CPython-looking suffix candidates
  unless a separately qualified ABI supports them.
- [ ] **Task:** Validate the Pon ABI/build identity before `dlopen` where
  packaging metadata permits; validate function-table version/features before
  `PyInit_*`.
- [ ] **Test:** Load a valid Pon extension and reject missing, stale, wrong
  version, wrong architecture, CPython `cp314`, CPython `abi3`, and renamed
  binaries with actionable errors.
- [ ] **Acceptance:** Rejection occurs before extension initialization and
  filename renaming cannot bypass the ABI policy.

## P1 — Qualify real dependencies

- [ ] **Story:** Build the initial package corpus from OMP2's actual Python
  dependency graph and identify each package's native modules and C API usage.
- [ ] **Task:** For every candidate, record source build configuration, native
  system dependencies, Pon API features used, and unsupported code paths.
- [ ] **Test:** Run package smoke tests and selected upstream tests against the
  Pon build; compare specified observable behavior with CPython.
- [ ] **Test:** Exercise buffer aliasing/lifetime and thread/GC behavior for
  packages that use those protocols.
- [ ] **Acceptance:** Report exact versions/platforms and classify each result
  as Pon-rebuildable, CPython-worker-required, or unsupported; do not claim
  ecosystem-wide support from a passing fixture.

## P2 — Evaluate a portable handle ABI

- [ ] **Enabler:** Compare HPy Universal's handle, lifetime, type, and module
  initialization requirements with Pon's current pin/root system.
- [ ] **Story:** Implement a minimal experimental HPy extension only after the
  contract and loader identity are stable.
- [ ] **Test:** Verify handles across calls, exceptions, GC, callbacks, and
  module teardown; build on macOS and Linux targets selected by the project.
- [ ] **Acceptance:** Decide whether to proceed based on implementation cost,
  package availability, and test evidence; otherwise record the reason to
  defer.

## P2 — Evaluate allocation elimination inspired by X2

- [ ] **Enabler:** Select a typed-region temporary-object pattern and define
  its escape/materialization conditions in PON IR terms.
- [ ] **Task:** Add analysis-only candidate reporting before code elimination.
- [ ] **Test:** Cover aliasing, identity, mutation, callbacks, exceptions,
  iteration, fallback, GC roots, and JIT/AoT differential behavior.
- [ ] **Test:** Benchmark allocation count, GC work, peak RSS, compile time,
  and runtime against an unchanged baseline.
- [ ] **Acceptance:** Enable only if correctness gates pass and improvements
  repeat across representative workloads; otherwise keep the optimization
  disabled and record results.

## Deferred decision — CPython `abi3` or full ABI

- [ ] Identify a real OMP2 dependency that cannot be rebuilt against Pon or
  moved behind a CPython worker.
- [ ] Inventory required stable symbols, inline header operations, data
  structures, buffer/thread contracts, and wheel install behavior.
- [ ] Create a separate ADR before accepting any CPython binary-compatibility
  promise.
- [ ] Require a representative binary corpus, negative ABI tests, and package
  upstream tests before enabling a stable-ABI suffix.
