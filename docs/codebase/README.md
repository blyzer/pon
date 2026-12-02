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
- [C versus Rust](c-versus-rust.md) — why the project should keep Rust as the
  implementation language while exposing C-compatible boundaries where the
  declared intent needs interoperability.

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

