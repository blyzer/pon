# 0008 — Verify the collector and memory safety on the shipped code

- Status: Proposed
- Date: 2026-12-28

## Context

**Problem.** Pon's collector stops all threads, marks and sweeps
(`Heap::collect`, `pon-gc/src/lib.rs`). It frees what no root reports. Roots come
from a hand-written list, thread states and stacks; edges come from
trace callbacks that each type writes. A forgotten root or a careless finalizer
is a use after free, and no compiler check notices it.

**Drivers.** Missing roots are the largest family of defects in Pon's history (10
of 51). Three more memory defects were found at `f567611`:

| Defect | Found by |
|---|---|
| A finalizer left freed pointers in a dict or set that was still reachable from a dead object; the next collection followed them | AddressSanitizer and Valgrind on existing tests |
| A weak reference returned an object that was then finalized while in use | Source audit; object graphs with finalizers confirm it |
| The `__module__` strings of three built-in types were never reported as roots | Corpus with forced collection and poison |

Open pull request 44 fixes the crash of the first and the whole second; the third
remains. A dead young object is still kept without being traced there, which is
why rule 3 below is needed. None of them is
in the mark or sweep algorithm. A model of that algorithm would not show whether
the root list and the trace callbacks are complete.

**Limits of the tools.** Miri cannot run `pon-runtime`, which holds most of the
unsafe code. AddressSanitizer does not check loads in generated code. Loom found
one possible missed signal on arm64, which was not observed in a run.

## Decision

1. **Force collections on every pull request.** The JIT corpus runs with
   `PON_GC_STRESS=100 PON_GC_POISON=1`, and `scripts/gc-stress` joins the gate.
   Period 10 runs nightly.
2. **Test the collector as a graph.** proptest builds graphs with cycles, young
   objects, finalizers and weak references over several rounds, and compares them
   with a simple Rust model. That model is the executable reference; there is no
   second specification.
3. **Rules for runtime code:**
   - After finalization, an object must be safe to trace. A finalizer leaves
     empty containers and null pointers.
   - Every holder of an object is a root or is traced. A type with a namespace
     is registered with `register_namespaced_type`.
   - User code never sees an object that has been finalized.
   - A new type that holds references brings a `gc-stress` case.
4. **Keep the unsafe boundary narrow before adding tools.** New code that holds an
   object across a possible collection uses `Rooted`, `HeldRoots` or
   `alloc_traced`. C API descriptors check the type of the instance before they
   use an offset.
5. **AddressSanitizer runs weekly** on Linux, on the CLI tests, with free slots
   poisoned. Its hooks are compiled only for that job. Valgrind is used by hand.
6. **Any job that sets `RUSTFLAGS` repeats `-Cforce-frame-pointers=yes`.** The stack
   scan depends on it.
7. **Concurrency:** plain threaded tests of the real code are the standing check. Loom
   on the real `pon-gc/src/handshake.rs` and the inline-cache cell is a trial of six
   months. It replaces `pon-gc/tests/loom_barrier.rs`, which checks a copy of a
   mode that no production code turns on.
8. Make the one-word pointer fix that Miri needs in `Span::new`. Do not start a Miri
   job yet.

## Consequences

- **Performance:** no cost in production. In CI: corpus 130 CPU s and `gc-stress`
  36 (release); debug builds take longer. ASan takes about 1,950 CPU s a week.
- **Memory:** 70 MB for `gc-stress`, 226 MB at most for a corpus program, 1.4 GB
  for the ASan run.
- **Security:** a use after free that a Python program can reach is a security
  defect as well. These are fixed before any new tool is added.
- **Compatibility:** none for the ABI. The time at which finalizers run stays
  unspecified.
- **Implementation:** WP1, WP3, WP8, WP9, WP13 and WP14 of the plan.
- **Validation:** the new cases fail on `f567611` and pass after the fixes. The first
  ASan job after pull request 44 shows nothing outside its list of known tool limits.
- Loom needs import switches in production files. The release code of `pon-gc` was
  identical with and without them.
- Still open: races in runtime data in general, errors inside bundled C libraries,
  and one crash of a second thread seen once under Valgrind.
- **Reconsider** Miri or Kani if `pon-gc` gets much more unsafe pointer code;
  ThreadSanitizer after a data race; the Loom trial after six months; all of it
  if the collector becomes concurrent, generational or moving.

## Alternatives considered

- **Formal proof of mark and sweep (Verus, gdp-wired).** Rejected. The defects are
  elsewhere, and raw pointers and callbacks fit these tools badly. Verus was not
  tried; gdp-wired was judged from its documentation.
- **A model in TLA+ or Quint.** Rejected. It checks a description. Loom checks the
  handshake type that ships.
- **Kani on allocation and sweep.** Deferred. A sweep over 70 slots took 41 CPU s and
  the large-object harness did not finish. A plain exhaustive test covers the slots.
- **Valgrind in place of ASan.** Possible, and it needs no code. It costs 3,227 CPU s,
  misses freed slots, and does not run on Apple Silicon.
- **ASan on every pull request.** Rejected for its cost.
- **Precise roots only, without the stack scan.** A change of design and not of
  verification; out of scope.

## Evidence and implementation map

- Collector: `pon-gc/src/lib.rs` (`Heap::collect`, `HeapState::sweep`, `Span::new`),
  `pon-gc/src/handshake.rs`, `pon-gc/src/properties.rs`.
- Roots: `collect_impl` in `pon-runtime/src/abi.rs`; `pon-runtime/src/stackmap.rs`,
  `sync.rs`, `gcroot.rs`, `rooted.rs`.
- Forced collection: `scripts/gc-stress/`, [diagnostics](../gc-diagnostics.md).
- Current guarantees: [GC and threading contract](../contracts/gc-threading.md).
  Update it when rule 3 is accepted.
- Patches and reproductions: `docs/verification/evidence/fuzz-asan/`,
  `miri-loom/`, `property/`, `defects/`.
- [Verification plan](../verification/plan.md), sections 6, 7 and 12;
  [ADR 0003](0003-no-gil-gc-coordination.md) for the stop protocol;
  [ADR 0007](0007-layered-verification.md) for the tiers.
- Measurements are from Linux x86-64. Except for pull request 44, nothing here is
  implemented.
