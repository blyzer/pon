# Workspace map

## Top-level dependency flow

| Crate | Responsibility | Important public seam |
| --- | --- | --- |
| `pon` | CLI, package manager, project/environment operations | `cli`, `run`, `resolve`, `install` |
| `pon-ir` | Ruff Python 3.14 parsing, desugaring, lowering, shared IR | `parse_module_source`, `lower_source`, `Module` |
| `pon-codegen` | Shared IR to Cranelift CLIF; baseline and optimizing tiers | `compile_ir_module`, `compile_optimized_ir_module` |
| `pon-jit` | In-process JIT, tier-up, feedback, OSR, inspection | `tierup`, `register_functions` |
| `pon-aot` | Cranelift object emission, reachable modules, native linking | `build`, `link_executable` |
| `pon-aot-dynamic` | Dynamic-code hooks for AoT executables | `pon_aot_install_dynamic_hooks` |
| `pon-runtime` | Python object model, builtins, C API bridge, helper ABI | `abi`, `object`, `types`, `capi`, `native` |
| `pon-gc` | Green Tea heap, tracing, barriers, stop-the-world handshake | `Heap`, `GcTypeInfo`, `RootSource` |
| `pon-abi` | Stable ABI façade and layout/version constants | `RUNTIME_HELPERS`, `ABI_VERSION` |
| `pon-conformance` | CPython differential suites, fuzzing, floor ratchets | suite CLI and scoreboards |

## Source-module landmarks

### Frontend and IR

- `pon-ir/src/parse.rs`: calls Ruff's parser and produces Ruff's Python AST.
- `pon-ir/src/desugar.rs`: normalizes syntax before lowering.
- `pon-ir/src/lower.rs`: owns lowering state, scopes, source spans, dynamic
  sink discovery, and dispatch to focused lowering modules.
- `pon-ir/src/lower/*.rs`: assignment, classes, comprehensions, control flow,
  functions, generators, imports, pattern matching, strings, exceptions, and
  context managers.
- `pon-ir/src/ir.rs`: `Module`, `Function`, `Block`, `InstKind`, `Terminator`,
  constants, and operation enums.
- `pon-ir/src/print.rs`: stable human-readable IR rendering used by tests and
  inspection.

### Code generation and execution

- `pon-codegen/src/baseline.rs` and `baseline/*.rs`: boxed tier-0 lowering.
- `pon-codegen/src/baseline/small_int.rs` and `optimizing.rs`: the inline
  small-int paths of the optimizing tier, and which functions get them.
- `pon-jit/src/tierup.rs`: hotness probes, background compilation, dispatch,
  and on-stack replacement.
- `pon-aot/src/reachable.rs`: discovers modules/functions needed by an AoT
  image; `entry.rs`, `object_module.rs`, and `link.rs` produce the executable.

### Runtime and compatibility

- `pon-runtime/src/object.rs`: object headers, types, pointers, and object
  allocation conventions.
- `pon-runtime/src/types/*.rs`: Python built-in and runtime-visible types.
- `pon-runtime/src/abi.rs` and `pon-runtime/src/abi/*.rs`: helper declarations,
  boxed operations, calls, exceptions, containers, strings, iteration, and
  imports.
- `pon-runtime/src/capi/*.rs`: CPython C-API-compatible behavior and extension
  bridge, including argument parsing, errors, numbers, objects, strings, and
  type objects.
- `pon-runtime/src/native/*.rs`: native implementations of Python modules.
- `pon-runtime/src/thread.rs`, `thread_state.rs`, `stackmap.rs`, and `sync.rs`:
  threads, exceptions, GC-safe regions, and generated-code root coordination.
- `pon-gc/src/lib.rs` and `handshake.rs`: span allocation, marking, finalization,
  stack roots, write barriers, and stop-the-world coordination.

### Tooling and proof

- `pon/src/cli.rs`: command dispatch for `run`, `build`, `repl`, and package
  operations.
- `pon/src/index`, `resolve`, `install`, `wheel`, and `sdist`: package-manager
  pipeline.
- `pon-conformance/src/suite.rs`, `aot.rs`, `full.rs`, `fuzz.rs`, `ratchet.rs`,
  and `ledger.rs`: differential execution and ratcheted evidence.

## Workspace contracts

The root `Cargo.toml` is the dependency registry. Member manifests use
`*.workspace = true`, and every member manifest has `[lints] workspace = true`.
New crates and dependencies must preserve that arrangement; see the root
[`AGENTS.md`](../../AGENTS.md).

