# pon codebase guide

This folder is the architectural companion to the repository README. It is
based on a repository scan performed on 2026-12-02.

## Contents

- [Workspace map](workspace-map.md) — crates, responsibilities, dependencies,
  and the main source-module seams.
- [Symbols and AST](symbols-and-ast.md) — the important public types/functions,
  the Python AST-to-PON-IR shape, and how to refresh a deeper inventory.
- [Execution diagrams](diagrams.md) — JIT, AoT, ABI, GC, and package-manager
  flows.
- [Code diagrams](diagrams/README.md) — source-anchored visual sheets for the
  frontend/IR, execution tiers, runtime/GC/ABI, and CLI/proof paths.
- [C versus Rust](c-versus-rust.md) — why the project should keep Rust as the
  implementation language while exposing C-compatible boundaries where the
  declared intent needs interoperability.
- [Native C-extension contract](../contracts/capi.md) — current Pon-header
  source-rebuild contract, object/type translation, GC pinning, loader, and
  explicit non-claims about CPython binary compatibility.
- [Source-distribution build contract](../contracts/package-building.md) —
  current PEP 517 sdist-to-wheel flow and the fixture-only Flit bridge.
- [Extension compatibility design](../designs/native-extension-compatibility.md)
  — proposed capability tiers, diagrams, package qualification, and build gates.
- [Code-change audit](branch-change-audit.md) — implementation changes in this
  branch versus `upstream/main`, with the documentation disposition for each.
- [Historical code-change map](historical-change-map.md) — upstream-author and
  branch code history grouped by architectural concern and linked to its
  durable documentation.
- [Compiler/runtime implementation map](../designs/compiler-runtime-implementation.md)
  — current IR-to-native paths, implementation seams, and feature verification.
- [Package-manager implementation map](../designs/package-manager.md) — current
  resolution/build/install path and the boundary between wheel building and
  runtime compatibility.
- [X2 transfer assessment](../designs/x2-transfer-assessment.md) — which X2
  verification and optimization ideas fit Pon's IR/runtime, and which do not.
- [Architecture decisions](../adr/README.md) and [implementation plan](../ways-of-work/plan/native-extension-compatibility/project-plan.md)
  — durable boundary decision and prioritized follow-on work.

## Scope and evidence

The scan covered all workspace members listed in the root `Cargo.toml`, all
tracked Rust source files under those members, every member manifest, the root
README, and `AGENTS.md`.

Measured in this checkout:

- 10 workspace crates.
- 431 Rust source files across those crates.
- 160 Rust files in `pon-runtime`.
- `pon-runtime/include/pon_capi/runtime.h` is present and defines the runtime
  family of the CPython-compatible C API; its inline implementation is in the
  adjacent `runtime_inline.h`.
- The generated-code runtime ABI is implemented in Rust (`extern "C"`,
  `#[unsafe(no_mangle)]`) and described by `pon-runtime/src/abi.rs` and
  `pon-abi/src/lib.rs`.

The symbol index is intentionally architectural rather than a pasted copy of
every private helper in a very large runtime. The source remains authoritative;
the commands at the end of [Symbols and AST](symbols-and-ast.md) reproduce the
inventory when symbols change.

## How to read the implementation

Start with the [frontend/IR sheet](diagrams/frontend-ir.svg), then the
[execution tiers sheet](diagrams/execution-tiers.svg). Follow the solid path
from `pon-ir/src/parse.rs` through `pon-ir/src/ir.rs` and then split at
`pon-codegen`: the same project IR feeds the boxed baseline tier and the typed
optimizing tier. The JIT path ends in `pon-jit`; the AoT path continues through
`pon-aot/src/object_module.rs` and `pon-aot/src/link.rs`.

Then open the [runtime and GC sheet](diagrams/runtime-gc.svg). It explains
why a call emitted by Cranelift is not a separate implementation: both JIT and
AoT code use the helper declarations in `pon-runtime/src/abi.rs`, which reach
the object model, thread state, and `pon-gc`. The C headers are a compatibility
surface over the Rust implementation, not a second runtime.

Finally use the [package and proof sheet](diagrams/package-proof.svg) together
with `workspace-map.md` to understand how the CLI, managed environment, and
conformance suites exercise the same compiler/runtime path.

