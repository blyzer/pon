# 0004 — Qualify behavior with ratcheted CPython differential evidence

- Status: Accepted (retrospective record of the current conformance policy)
- Date: 2026-12-19

## Context

The initial conformance work added a CPython comparison corpus and a target
ratchet (`04853a2`, `e2bcbf5`). Later commits added full-suite execution,
separate AoT parity, fuzzing, and free-threaded stress. The current project
contract compares observable output against CPython 3.14.0 under a pinned
environment and stores passing modules in committed floor files.

## Decision

1. Use byte-exact differential results against the pinned CPython version as
   the compatibility evidence for corpus modules.
2. Track passing modules in committed floors and fail the gate if a previously
   passing module regresses; keep JIT and AoT floors separate.
3. Record known CPython-oracle divergences in the divergence ledger rather than
   weakening an expected result without an explicit explanation.
4. Treat the floors as the authoritative ratcheted baseline, not as proof of
   complete Python or standard-library compatibility.
5. Keep full-suite, fuzz, benchmark, tier-0-only, and free-threaded stress
   results distinct; passing one is not evidence that the others passed.

## Consequences

- A feature or optimization that changes observable behavior needs a focused
  regression test and the relevant differential JIT/AoT coverage.
- Adding a corpus module requires its expected behavior to be verified against
  the pinned CPython reference before the floor is advanced.
- Published module counts can change; the checked-in JSON floor files, not a
  copied count in prose, define the baseline.
- A green floor proves only the listed corpus and configured checks. It does
  not establish arbitrary package, C-extension, or full CPython test-suite
  compatibility.
- The vendored CPython source revision and the oracle executable version are
  separate evidence. Verify and report the executable actually used; a
  `cpython_tag` copied from the vendored revision is not sufficient runtime
  provenance.

## Evidence and implementation map

- The [conformance contract](../contracts/conformance.md) describes the
  current suites, environment, floors, and standing gate.
- `pon-conformance/src/ratchet.rs`, `scoreboard.rs`, and `suite.rs` implement
  the evidence and regression checks.
- `conformance-floor.json`, `aot-parity-floor.json`,
  `conformance-full-floor.json`, and `pon-conformance/divergence-ledger.toml`
  are the current data sources.
- The [historical code-change map](../codebase/historical-change-map.md)
  connects the test infrastructure commits to this policy.