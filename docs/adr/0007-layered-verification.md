# 0007 — Layered verification with development-only tools

- Status: Proposed
- Date: 2026-12-28

## Context

**Problem.** Pon has good checks, but some are not run and some cannot fail. At
`f567611`, 22 of 263 corpus programs are in no suite, `scripts/gc-stress` is not
in CI, and the template fuzzer returns success when programs differ. Five of the
22 programs show real defects. Memory errors occur in plain Python programs that
CI passes.

**Drivers.**

- Defects that matter most: memory errors, wrong results, locks that stay held.
- A small project: every report needs a person's time.
- Limited CI: 4-core Linux machines, macOS runners often not available, 16 GB
  development machines.
- Production builds must not depend on verification tools.

**Evidence.** Tools were tried on the real code, with twelve planted defects to
compare them. The planted defects were chosen by hand and give no detection rate.
Unlisted corpus programs, forced collection and plain threaded tests found the
real defects at the lowest cost. AddressSanitizer found one more. Kani,
cargo-mutants, Shuttle and proptest-state-machine found no real defect; fuzzing
found three minor ones. Costs are in the [plan](../verification/plan.md),
section 3.

## Decision

1. Use the tools that Pon has, completely, before adding one: `cargo test`,
   proptest, the corpus and its floors, CPython's own suite, Hypothesis against
   CPython, `scripts/gc-stress`.
2. Run checks in five tiers: local, pull request, nightly, weekly, release. New
   checks may add about 5 CPU minutes to a pull request. Expensive ones run on
   a schedule. The plan sets budgets, seeds and artifacts.
3. proptest is the framework for properties of Rust code, with step vectors for
   stateful tests. Hypothesis is the framework for Python programs. It runs in
   CPython and drives Pon as a process. If all small cases can be listed in
   seconds, a plain loop comes first.
4. Test the shipped code. A model of copied code is accepted only when the real
   code cannot be built that way, and the test says so.
5. Verification tools are development-only. None is a production dependency.
   A hook in production code is off by default and has no measured cost.
6. A failure found by a scheduled job becomes a fixed test with the fix. A check
   that cannot fail is repaired or removed. The template fuzzer is removed.
7. The number of compiler warnings in `pon-gc` and `pon-runtime` may not rise.
8. No OMP2-specific code enters Pon. Pon can be verified without OMP2, and
   an orchestrator uses commands and exit statuses only. Tools that check Python
   code run on CPython.

Not adopted as standing jobs: Kani, Bolero, cargo-fuzz, Z3 and other solvers,
formal proof tools, Shuttle, cargo-mutants, ThreadSanitizer. The
[plan](../verification/plan.md) names the evidence that reopens each.

## Consequences

- **Performance:** none in production. A pull request costs about 3 CPU minutes
  more in release and an estimated 5.5 in debug builds, which CI uses.
- **Memory:** the selected checks measured so far stay below 2 GB; the limit for
  a new job is 8 GB.
- **Security:** advisories are checked weekly. Cranelift advisories are published
  under the name of Wasmtime, so a person has to read them.
- **Compatibility:** no change of an ABI or a language rule. More corpus files
  mean that more behavior is protected.
- **Implementation:** work packages WP2, WP7, WP10, WP11, WP15 and WP16 of the plan.
- **Validation:** each new test has to fail on a defect that it is meant to find,
  and pass on clean code. The added CI time is measured in the first pull request.
- Not covered: arithmetic over all 64-bit values, data races in general, and
  every unknown defect. Passing checks are not a proof.
- **Reconsider** if a kind of defect escapes twice that a rejected tool would
  find, if the optimizing compiler becomes the default, if the added time exceeds
  5 CPU minutes, or if Pon accepts another untrusted binary format.

## Alternatives considered

- **One tool for each of twelve layers.** Rejected. Several layers would find the
  same defects, and each adds a toolchain and reports to read.
- **Bolero as one interface for properties, fuzzing and Kani.** Rejected. It
  would need a migration for a gain that only Kani users have. Judged from its
  documentation, not tried.
- **Coverage-guided fuzzing in CI.** Rejected. 3.4 million inputs to
  `marshal.loads` found no crash, and proptest finds the planted defect there
  as quickly.
- **Kani for the pure helpers.** Deferred. Listing all small cases took 1 s where
  Kani needed more than a minute, and Kani gave a false alarm.
- **Formal proof of runtime parts.** Rejected. The defects were in connections
  between parts and in raw-pointer code, where these tools help least.
- **No change.** Rejected. Existing CI passes with memory errors in it.

## Evidence and implementation map

- [Verification plan](../verification/plan.md): matrix, tiers, work packages,
  register of tools. [Compatibility](../verification/compatibility.md): the
  oracle and the OMP2 boundary. Scripts and patches are in
  `docs/verification/evidence/`.
- Today's gate: `scripts/gate.sh`, `.github/workflows/conformance.yml`.
- Properties: `pon-runtime/src/properties.rs`, `pon-gc/src/properties.rs`,
  `scripts/properties/test_against_cpython.py`.
- Template fuzzer: `pon-conformance/src/fuzz.rs`, `SuiteName::Fuzz` in
  `pon-conformance/src/main.rs`.
- Related: [ADR 0004](0004-ratcheted-differential-conformance.md) for the
  differential policy, with an amendment proposed in the plan, and
  [ADR 0008](0008-collector-and-memory-safety-verification.md) for the collector.
- All measurements are from Linux x86-64. Nothing in this record is implemented.
