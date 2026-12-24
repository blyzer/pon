# 0002 — Use one source IR for native execution modes

- Status: Accepted (retrospective record of the implemented architecture)
- Date: 2026-12-19

## Context

Pon's initial implementation established Python lowering, Cranelift codegen, a
JIT tier-up driver, and AoT object emission as separate workspace components
that consume a shared IR (`21efc88`, `be6c0bb`, `a9ec5a9`, and `2dfa1ca`). The
current README describes the same design as one IR, two native paths, and one
runtime helper ABI. The project does not execute Python bytecode or retain an
interpreter tier.

The history and current source establish the architecture, but the original
commits do not preserve a complete written comparison of alternatives. This
ADR records the observable design and the constraints it imposes; it does not
attribute undocumented rationale to the upstream author.

## Decision

1. Parse the supported Python source into PON IR and keep that IR as the shared
   handoff to the baseline compiler, optimizing compiler, JIT, and AoT paths.
2. Keep the baseline boxed tier as the broad-coverage execution path. Add typed
   optimizations as a separate path that can fall back to baseline lowering
   where it cannot cover a function or region.
3. Generate native code through Cranelift and have JIT and AoT code call the
   same Pon runtime helper ABI; do not create independent runtime semantics for
   the two deployment modes.
4. Keep ordinary AoT builds free of parser/JIT machinery. `--allow-dynamic`
   explicitly selects the optional dynamic archive, including when source
   modules may be created or discovered only at runtime; do not add this cost
   to ordinary builds implicitly.

## Consequences

- A Python-language change belongs in the frontend/IR/runtime contract before
  it is considered complete in either execution mode.
- JIT and AoT behavior need separate differential evidence even though they
  share the frontend and runtime ABI.
- IR representation is an internal compiler boundary, not a serialized or
  versioned interchange format for external tools.
- Native compilation does not imply that every import is statically embedded;
  AoT reachability and skipped runtime-root modules are governed by the
  [AoT contract](../contracts/aot.md).
- An optimization is not a semantic change: it must preserve the baseline
  behavior or retain a correct fallback.

## Evidence and implementation map

- [Execution architecture design](../designs/compiler-runtime-implementation.md)
  explains the current code paths and the safe points for adding language and
  compiler features.
- [Runtime helper ABI contract](../contracts/runtime-abi.md) records the
  generated-code boundary shared by JIT and AoT.
- `pon-ir/src/parse.rs`, `pon-ir/src/ir.rs`, `pon-codegen/src/`,
  `pon-jit/src/`, `pon-aot/src/`, and `pon-aot-dynamic/src/` are the current
  implementation sources.
- [Historical code-change map](../codebase/historical-change-map.md) maps the
  relevant upstream implementation commits to this decision and its contracts.