# Compiler and runtime implementation map

Status: current source-oriented design map. The Rust implementation and
checked-in headers remain authoritative; this document is intended to help
locate the right seam when extending the compiler or runtime.

See [ADR 0002](../adr/0002-shared-ir-native-execution.md) for the architecture
decision, the [runtime helper ABI contract](../contracts/runtime-abi.md) for
the generated-code boundary, and the [AoT contract](../contracts/aot.md) for
reachability and linking behavior.

## Current execution paths

```mermaid
flowchart LR
    SRC[Python 3.14 source] --> PARSE[Ruff parser]
    PARSE --> DESUGAR[Desugar and lower]
    DESUGAR --> IR[Shared PON IR]
    IR --> BASE[Boxed baseline codegen]
    IR --> OPT[Typed optimizing codegen]
    BASE --> JIT[Cranelift JIT]
    OPT --> JIT
    IR --> OBJ[Cranelift object emission]
    OBJ --> LINK[System linker]
    JIT --> ABI[Shared Pon runtime helper ABI]
    LINK --> ABI
    ABI --> RT[Object model, builtins, native modules]
    RT --> GC[pon-gc]
    LINK -. optional dynamic archive .-> DYN[Parser/JIT hooks for eval and exec]
    DYN --> ABI
```

The baseline and optimizing paths are code-generation tiers, not bytecode
interpreters. The baseline uses boxed values as the broad-coverage path. The
typed path applies supported native operations and falls back where it cannot
cover a function or region. `pon-jit` owns in-process compilation and tier-up;
`pon-aot` emits object files and links them with a static runtime archive.
The current tier-up, background compilation, and OSR lifecycle is mapped in
the [JIT tier-up and OSR design](jit-tiering-osr.md).

## Ownership by implementation seam

| Change being made | Primary implementation seam | Required evidence |
| --- | --- | --- |
| Python syntax or source locations | `pon-ir/src/parse.rs`, `desugar.rs`, `lower.rs` | Parser/lowering tests and a differential corpus case. |
| Shared operation or control-flow representation | `pon-ir/src/ir.rs` and its lowering/codegen consumers | IR tests plus baseline JIT and AoT execution. |
| Boxed operation semantics | `pon-codegen/src/baseline.rs`, `pon-runtime/src/abi.rs` | Runtime-helper tests and differential JIT/AoT results. |
| Typed optimization | `pon-codegen/src/optimizing.rs`, `infer.rs`, `region.rs` | Guard/fallback tests, tier-0 comparison, and JIT/AoT parity. |
| Hotness, recompilation, or OSR | `pon-jit/src/` | Tiering tests and behavior comparison with tier 0. |
| Static module closure or executable linking | `pon-aot/src/` | Reachability diagnostics and the AoT parity suite. |
| Dynamic `eval`/`exec` in an AoT image | `pon-aot-dynamic/src/` plus `pon-aot/src/reachable.rs` | Positive opt-in test and a negative default-build test. |
| Object semantics or standard-library behavior | `pon-runtime/src/types/`, `native/`, and `abi/` | Runtime tests and differential coverage for affected operations. |

This is a routing guide, not a requirement to duplicate every implementation
in every tier. Shared IR and runtime helpers are the common semantic seam;
tests must exercise each execution mode that the change can affect.

## Runtime and ABI boundary

Generated Cranelift code calls runtime helpers declared by `pon-runtime`.
`pon-abi` publishes the current layout/version façade for generated-code and
embedder consumers; it is not the CPython-named extension ABI. Runtime errors
use the helper's sentinel and thread-state error convention, and Rust unwinding
must not cross an exported C boundary. See the
[runtime helper ABI contract](../contracts/runtime-abi.md) and separate
[C-extension contract](../contracts/capi.md).

Typed optimization runs only with `PON_OPTIMIZE=1`. Comparing with and without
it shows whether a problem is specific to that tier or in shared semantics. A tier-0 pass alone does
not qualify AoT linking, dynamic-code hooks, or native extensions.

## Safe implementation sequence

For a new Python operation, start from the syntax and semantics rather than
adding backend-specific code first:

1. Define parsing/lowering behavior and represent it in PON IR.
2. Implement the broad-coverage behavior in baseline codegen or a runtime
   helper, preserving the established exception and object rules.
3. Add a typed fast path only when its guards, boxing/materialization, and
   fallback are explicit.
4. Verify JIT behavior, then compile and run the same case through AoT.
5. Add the case to the ratcheted corpus only after byte-exact comparison with
   the pinned CPython reference.

Optimization candidates such as allocation sinking or float unboxing remain
proposals until implemented and measured; see the
[X2 transfer assessment](x2-transfer-assessment.md). Do not treat an IR type
annotation or Cranelift optimization as proof that a Python object allocation
has been removed safely.

## Source landmarks

- Frontend and IR: `pon-ir/src/parse.rs`, `desugar.rs`, `lower.rs`, and
  `ir.rs`.
- Code generation: `pon-codegen/src/baseline.rs` and `optimizing.rs`.
- Runtime calls and object behavior: `pon-runtime/src/abi.rs` and
  `pon-runtime/src/object.rs`.
- JIT: `pon-jit/src/tierup.rs` and adjacent modules.
- AoT: `pon-aot/src/reachable.rs`, `object_module.rs`, and `link.rs`.
- Optional dynamic hooks: `pon-aot-dynamic/src/lib.rs`.
