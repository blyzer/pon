# Symbols, AST, and IR

## Architectural symbol index

| Layer | Symbols to start from | Why they matter |
| --- | --- | --- |
| Parse | `pon_ir::parse_module_source` | Ruff Python 3.14 AST entry point |
| Lower | `pon_ir::lower_source`, `lower_module`, `LowerError` | AST → shared IR boundary |
| IR | `Module`, `Function`, `Block`, `InstKind`, `Terminator` | The single representation consumed by all tiers |
| IR printing | `pon_ir::print::function_text` | Debug/test representation of lowered code |
| Baseline codegen | `pon_codegen::compile_ir_module` | Boxed tier-0 compiler |
| Optimized codegen | `pon_codegen::compile_optimized_ir_module` | Feedback-driven optimized compiler |
| JIT | `pon_jit::tierup` | Hotness, dispatch, background compile, OSR |
| AoT | `pon_aot::build`, `pon_aot::link_executable` | Object generation and native linking |
| Runtime ABI | `pon_runtime::abi::HELPERS` | Single helper declaration table used by codegen/JIT |
| ABI façade | `pon_abi::{ABI_VERSION, RUNTIME_HELPERS}` | Version/layout metadata for embedders |
| Objects | `PyObject`, `PyObjectHeader`, `PyType` | Boxed Python object model |
| GC | `pon_gc::{Heap, GcTypeInfo, RootSource}` | Allocation, tracing, finalization, root protocol |
| Thread state | `PonThreadState`, `pon_thread_attach` | Exception, frame, thread, and GC coordination |
| C API bridge | `pon_runtime::capi`, `pon-runtime/include/pon_capi/*.h` | Rust implementation plus C header/inline compatibility surface |
| Conformance | `pon_conformance` suite runners | Differential proof against CPython |

## AST-to-machine-code shape

1. Source text is parsed by Ruff at Python 3.14 semantics.
2. The Ruff AST is optionally desugared and lowered by `pon-ir`.
3. Lowering creates `Module` → `Function` → basic `Block`s containing
   `InstKind` operations and `Terminator`s.
4. `pon-codegen` translates that same IR to Cranelift for either baseline or
   optimizing compilation.
5. JIT code is installed in-process; AoT code becomes object files and then a
   linked executable.
6. Both paths call the same runtime helper ABI and object model.

The IR is not Python bytecode. It is a project-owned, typed/annotated control
flow representation with explicit values, blocks, calls, exceptions, and
runtime operations.

## ABI symbol families

The runtime's ABI is organized by the modules under `pon-runtime/src/abi/`:

- `attr`: attribute load/store and inline-cache-facing operations.
- `builtins`: builtin loading and runtime initialization helpers.
- `call`: function and callable dispatch.
- `exc`: exception creation, propagation, fetch/restore, and NULL-sentinel
  failure handling.
- `format`: formatting operations.
- `import`: module loading/import hooks.
- `iter`: iterator acquisition and next operations.
- `map`, `seq`, `str_`, `number`, `object`, `match_`: boxed Python operations.

`pon-runtime/src/abi.rs` contains `AbiTy`, `HelperDecl`, the helper table, ABI
layout records, and runtime state. `pon-abi/src/lib.rs` re-exports the types
needed by generated code and exposes version/layout constants. The separate
`pon-runtime/include/pon_capi/runtime.h` header defines the C-API runtime family
table (`PyPonCapiRuntime`), including the deliberate no-GIL/thread-state
compatibility behavior described in its comments. Its inline operations live in
`runtime_inline.h`; the broader header family is included by `Python.h`.

## What “AST saved” means here

This guide records the AST contract and the IR schema, not a serialized copy of
every source file's full Ruff AST. A full AST dump would be large, unstable
against parser-version changes, and less useful than the source plus the
project's IR printer. For a reproducible per-module AST/IR artifact, use the
existing parser/lowering APIs and `pon-ir::print::function_text`; when adding a
dump command, store its parser version, source hash, and ABI/toolchain pins
alongside the output.

## Refresh commands

These read-only commands reproduce the broad inventory used for this guide:

```sh
rg --files pon pon-ir pon-gc pon-runtime pon-codegen pon-jit pon-aot \
  pon-aot-dynamic pon-abi pon-conformance -g '*.rs' | sort
rg -n '^(pub(\\([^)]*\\))? )?(struct|enum|trait|type|fn|const|static) ' \
  pon*/src --glob '*.rs'
rg -n 'extern "C"|no_mangle' pon-runtime/src pon-gc/src pon-aot-dynamic/src
cargo metadata --no-deps --format-version 1
```

