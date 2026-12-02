# Understanding diagrams

## One frontend, two native paths

```mermaid
flowchart LR
    S[Python source] --> P[Ruff parser\nPython 3.14 AST]
    P --> D[Desugar]
    D --> L[pon-ir lowering]
    L --> IR[Shared PON IR]
    IR --> B[pon-codegen baseline]
    IR --> O[pon-codegen optimizing]
    B --> J[Cranelift JIT]
    O --> J
    IR --> A[Cranelift object]
    A --> X[Native linker]
    J --> JR[In-process execution]
    X --> XR[Standalone executable]
    JR --> ABI[pon-runtime helper ABI]
    XR --> ABI
    ABI --> OBJ[Object model + builtins]
    OBJ --> GC[Green Tea GC]
```

## Runtime ABI boundary

```mermaid
flowchart TB
    CG[Generated Cranelift code] --> H[pon-runtime/src/abi.rs\nHELPERS table]
    H --> R[Runtime Rust implementation]
    R --> O[PyObject / PyType / boxed values]
    R --> E[Thread-local exception state]
    R --> G[pon-gc Heap]
    EMB[Future/native embedders] -. C-compatible declarations .-> F[pon-abi façade]
    F --> H
    F --> V[ABI version + layout constants]
```

The dotted edge is intentional: `pon-abi` is the Rust façade for generated code
and embedders, while `pon-runtime/include/pon_capi/runtime.h` is the checked-in
CPython-extension compatibility header for the runtime family.

## GC and generated-code roots

```mermaid
sequenceDiagram
    participant Code as Generated code
    participant RT as Runtime helper
    participant GC as pon-gc Heap
    participant T as Thread/stack state
    Code->>RT: call pon_* helper
    RT->>T: publish explicit roots / scan boundary
    RT->>GC: allocate, mark, or request collection
    GC->>T: handshake and stop mutators
    GC->>GC: precise roots when available\notherwise conservative scan
    GC-->>RT: live objects / finalized state
    RT-->>Code: pointer result or NULL + pending error
```

## Package-manager path

```mermaid
flowchart LR
    CLI[pon CLI] --> MAN[pyproject.toml]
    MAN --> REQ[Requirement parser]
    REQ --> IDX[Simple index / direct URL / VCS]
    IDX --> RES[PubGrub resolver]
    RES --> LOCK[pon.lock]
    LOCK --> DL[Download + hash verification]
    DL --> INST[Wheel/sdist/editable install]
    INST --> ENV[Managed environment]
    ENV --> RUN[pon run]
    RUN --> IR[Same parse → IR → runtime path]
```

