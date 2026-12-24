# Native-extension compatibility design

Status: implementation design and qualification proposal. The current
implementation is summarized separately from proposed tiers. See the
[C-extension contract](../contracts/capi.md) for normative current behavior
and [ADR 0001](../adr/0001-extension-compatibility-tiers.md) for the boundary
decision.

## Goal and non-goals

Make it possible to say, package by package, which Python dependencies can run
under Pon, which can be rebuilt against Pon's C API, which require a portable
handle/data interface, and which must stay on CPython. Preserve Pon's object
model, no-GIL direction, and standalone AoT path while improving extension
coverage safely.

This design does not promise that NumPy, SciPy, pandas, PyTorch, or arbitrary
CPython wheels work. It does not propose changing Pon's internal object header
to CPython's layout or implementing the full CPython ABI as the first step.

## Compatibility dimensions

| Dimension | Current Pon boundary | Evidence still needed for broader compatibility |
| --- | --- | --- |
| Object | Pon object pointers; custom `ob_type`/`gc_meta` header; type twins at the C boundary; GC roots via pinning. | Stable cross-boundary identity, all lifetime/escape cases, and any new wrapper handle semantics. |
| API | CPython-named subset routed through Pon family tables and inline wrappers. | A generated symbol/API inventory and per-operation conformance coverage. |
| ABI | Pon header/bootstrap plus `PyPonCapi` function tables; rebuild required. | Version negotiation, target/layout probes, admission rules, and any separately selected standard ABI. |
| Behavior | Existing unit fixtures cover selected single-/multi-phase modules and C API operations. | Package-specific behavioral tests for buffers, callbacks, errors, threads, and real dependencies. |

## Existing source-rebuild path

```mermaid
flowchart LR
    SRC[Extension C/C++/generated source] --> BUILD[Build against Pon Python.h]
    BOOT[Pon bootstrap + argument support] --> BUILD
    BUILD --> SO[Pon-rebuilt native module]
    SO --> FIND[Import suffix candidate]
    FIND --> OPEN[dlopen RTLD_NOW / RTLD_LOCAL]
    OPEN --> HANDSHAKE[PyPon_SetCapi size check + twin registration]
    HANDSHAKE --> INIT[PyInit_* / multi-phase create and exec]
    INIT --> TABLES[PyPonCapi family tables]
    TABLES --> PONOBJ[Pon objects + GC pin/root integration]
    CPY[Prebuilt CPython cp314 / abi3 binary] -. not qualified .-> OPEN
```

Pon already implements the source-rebuild path: `pon-runtime/src/capi/mod.rs`
exports the loader, `Python.h` declares the custom header and API wrappers,
`pon_capi_bootstrap.c` provides the extension-local twin globals, and tests
compile C fixtures into temporary `.pon.so` modules. `twin.rs` maps runtime
types to C-facing `PyTypeObject` twins. This is more than a conceptual shim,
but it is still a Pon-specific ABI. The fixture builder and loader tests live
in `pon-runtime/src/capi/mod.rs`; argument and ownership fixtures also live in
`pon-runtime/src/capi/args_test.rs`.

Source-distribution building is a separate package-manager stage. `pon/src/sdist`
uses an isolated build environment and PEP 517 hooks to produce and validate a
wheel; successful wheel construction does not qualify a contained native
extension for Pon's C API. The current implementation and its exact Flit test
fixture exception are specified in the
[source-distribution build contract](../contracts/package-building.md).

```mermaid
flowchart LR
    SDIST[Source distribution] --> PEP517[Isolated PEP 517 build]
    PEP517 --> WHEEL[Built wheel]
    SDIST -->|Exact fixture identity + test gate| FIXTURE[Test-only Flit fixture bridge]
    FIXTURE --> WHEEL
    WHEEL --> VALIDATE[Wheel tag validation]
    VALIDATE --> INSTALL[Ordinary wheel installation]
    INSTALL -. separate proof .-> CAPI[Pon C API/package qualification]
```

### Important distinction: `PyObject` is not the whole C ABI

The C-header `PyObject` and internal Rust `PyObjectHeader` have a Pon
header (`ob_type`, `gc_meta`) without `ob_refcnt`. C reference operations route
through Pon's pin table; `Py_REFCNT` does not expose a count. Type identity is
provided through `Py_TYPE()` and foreign type twins. Some header declarations
mirror CPython shapes only to compile source and must not be read as live Pon
object fields.

This deliberately differs from CPython's binary contract. Implementing a
`PyObject` name or a `#[repr(C)]` header does not implement object identity,
API symbols, allocation/refcount behavior, buffer ownership, thread state,
extension initialization, or the package-specific behavior that compiled code
assumes. A future CPython-facing wrapper would need a stable handle map and
explicit rooting/mutation/identity rules, and would still need the other three
compatibility dimensions.

## Proposed capability tiers

These are admission and reporting tiers, not claims that each interface is
already implemented.

| Tier | Capability | Status and rule |
| --- | --- | --- |
| 0 — Pon-native | Pure Python modules that lower, plus Rust-native modules built into Pon. | Existing default path; subject to current language and module coverage. |
| 1 — Pon C API | Native extensions rebuilt against Pon headers and bootstrap. | Implemented in part; qualify each extension/API subset, publish a Pon ABI/build identity, and never infer compatibility from a filename. |
| 2 — Portable handles/data | Evaluate HPy Universal for extension handles and explicit buffer/Arrow C Data/DLPack paths for data exchange. | Future evaluation. HPy is a distinct API/ABI and existing CPython extensions generally need porting/rebuilding; Arrow/DLPack do not themselves implement Python objects. |
| 3 — CPython Limited API | Selected `abi3` binary loading with the required CPython stable symbols and behavior. | Research only; requires deliberate ABI commitment and a separate compatibility suite. No current `abi3` support claim. |
| Fallback — CPython worker | Run packages requiring CPython-specific ABI in a supervised CPython process. | OMP2 execution-provider responsibility, not a Pon in-process compatibility tier. Use versioned IPC and explicit capabilities. |

The provider choice belongs above the language runtime. The following is a
target OMP2 arrangement, not a statement that Pon already implements this
provider contract:

```mermaid
flowchart LR
    REQ[Extension request] --> RES[Capability resolver]
    RES --> EVID[Package + ABI evidence]
    EVID -->|Tier 0 or qualified Tier 1| PON[Pon worker]
    EVID -->|Tier 2 when implemented| PORTABLE[Portable-handle worker/API]
    EVID -->|CPython ABI required| CPY[Supervised CPython worker]
    EVID -->|No qualified path| REJECT[Clear unsupported result]
    PON --> SOURCE[Pure Python / Pon Rust modules]
    PON --> REBUILD[Pon-header source rebuild]
    PON -. separate approval .-> LIMITED[Future Limited-API path]
    PORTABLE --> HPY[HPy or explicit data interface]
    CPY --> IPC[Versioned IPC / capability result]
```

The full CPython ABI is not a tier in the initial roadmap: it would require
matching every layout and behavior an extension consumes, not just public
`PyObject` declarations. Where process isolation is already available, a
CPython worker is a better-scoped fallback for such dependencies.

## Object-wrapper option for a future binary bridge

Conceptual pseudocode only; this is not a compilable C layout or a proposed
definition of CPython's opaque type:

```text
CompatPyObject {
    cpython_header: CPythonHeader,
    pon_handle: PonObjectHandle,
};
```

is an option for a future adapter, not the current implementation and not a
standalone ABI solution. Before implementation, define:

1. A canonical mapping so repeated crossings preserve `is` and pointer
   identity where the API requires it.
2. A root/pin owned by each live wrapper and its exact release point, including
   cycles, exceptions, callbacks, finalizers, and extension-held references.
3. How C writes through a buffer or object field become visible to Pon, and how
   Pon mutations remain visible to C.
4. A rule for immediate/tagged values and singleton objects, which may not have
   an independently addressable heap allocation.
5. Whether a wrapper is created per interpreter/process or shared, and how
   concurrent calls are synchronized without pretending Pon's no-op GIL API
   provides a lock.

Prefer an opaque handle ABI (HPy-like or Pon-specific) for new extensions if
these constraints make a CPython-shaped mirror too costly. Do not introduce a
wrapper solely to advertise a `PyObject` struct.

## Native package support strategy

Classify dependencies by what they actually need:

| Dependency shape | Preferred path | Qualification notes |
| --- | --- | --- |
| Pure Python and supported stdlib imports | Tier 0 | Run source-level tests; native wheel not required. |
| C/C++/Cython code using supported public operations | Tier 1 rebuild | Build against Pon's `Python.h` and bootstrap; inspect generated code for direct CPython field access; run package tests. |
| PyO3/Rust extension | Pon-specific PyO3/FFI configuration or native Rust integration | Ordinary PyO3 targets CPython's FFI and object rules; `cargo build` success alone is not runtime compatibility. |
| NumPy/SciPy/pandas/PyTorch | No blanket claim | Qualify their concrete C APIs, data/buffer protocols, type layouts, threading, and native dependencies separately; otherwise use CPython worker or a selected native alternative. |
| Rust library already usable from OMP2 | Direct Rust integration | Prefer this when a Python API is unnecessary; it avoids Python extension ABI emulation. |
| Existing CPython `abi3`/version-specific wheel | Tier 3 only after qualification | A wheel tag or `.so` suffix cannot stand in for symbol/layout/behavior evidence. |

Alternative implementations such as Polars or Arrow are not drop-in
replacements for pandas' API; SQLite or Rust crypto bindings are not drop-in
replacements for every package API. Record API coverage and deviations instead
of calling them transparent substitutes.

### Package-specific failure modes to investigate

These are qualification questions, not statements that Pon currently supports
the packages:

| Package/class | Additional contracts beyond a generic `PyObject` header |
| --- | --- |
| NumPy | Its array C API and `PyArrayObject`/dtype conventions; data pointer, shape/stride, mutability, ownership and lifetime; native build dependencies. A pointer returned by an array accessor must remain valid while C uses it, and mutations must be visible to Pon. |
| SciPy | NumPy interoperability plus compiled Fortran/C/C++ components and BLAS/LAPACK/native-library discovery; qualify build and runtime behavior separately. |
| pandas | Cython-generated extension paths, NumPy/Arrow interchange, buffer ownership and versioned native components; Arrow or Polars is not a drop-in pandas API. |
| PyTorch | A large C++/Python binding surface, tensor-storage lifetime, allocator/device behavior, thread interactions, and substantial platform/build variation. |
| PyO3 packages | PyO3's FFI and runtime assumptions as well as Rust compilation; a successful `cargo build` is insufficient without a Pon-specific binding target and runtime tests. |

For every candidate, inspect generated C/Rust FFI for direct layout access,
private symbols, callbacks from native worker threads, buffer retention, and
assumptions about reference counts or the GIL. The proposed compatibility
record must attach evidence to the exact package version and target; there is
no package-level support implied by these examples.

## Loader and packaging work needed

The current `extension_suffixes()` includes `.pon.so` and, on some targets,
CPython-looking `cpython-314`, `.abi3.so`, and generic `.so` suffixes. The
loader then `dlopen`s and looks for `PyPon_SetCapi`. These candidate suffixes
do not establish CPython ABI compatibility; the actual extension must carry
the Pon bootstrap and use Pon's table. The future package contract should:

- define a Pon-specific `SOABI`/wheel tag and extension suffix;
- include the runtime ABI major/minor and target triple in build metadata;
- reject unsupported CPython ABI tags before `dlopen`;
- validate the C API version and required feature set before `PyInit_*`;
- give an actionable error describing source rebuild vs CPython-worker
  fallback;
- test platform-specific loader behavior without unloading a successful module
  while its function pointers remain reachable.

### Proposed handshake shape (not current behavior)

Make the next intentional Pon extension ABI include a stable prefix and
explicit version/features, rather than relying only on the current exact-size
drift guard. For example:

```c
typedef struct PyPonCapi {
    size_t struct_size;
    uint16_t abi_major;
    uint16_t abi_minor;
    uint64_t feature_bits;
    const PyPonCapiCore *core;
    /* remaining family-table pointers, append-only */
} PyPonCapi;
```

The bootstrap would declare its required major/minor and required feature
bits. The runtime would reject an incompatible major, an insufficient minor,
or missing feature bits before calling `PyInit_*`; `struct_size` would bound
which tail fields can be read. A major change breaks the ABI, a minor change
adds backward-compatible fields/features, and table members are never
reordered. Introducing this requires an intentional rebuild/migration of
existing Pon extensions; it is not binary compatibility with CPython.

Keep platform/architecture identity in package metadata and the wheel tag,
not as a guessed pointer-layout field. The package resolver must use the same
identity as the loader and must not accept CPython `cp314`/`abi3` tags as
aliases for the Pon ABI.

### Capability evidence record

Store package qualification as data so OMP2 can select a provider without
embedding runtime assumptions in ad hoc package-name checks. A minimal record
should contain:

| Field | Meaning |
| --- | --- |
| Distribution/version/source | Exact package artifact being evaluated. |
| Runtime/ABI | `pon`, C API major/minor, and required feature bits; or the selected fallback. |
| Build identity | Source vs binary, compiler, target triple, and build inputs. |
| Capabilities | Supported extension modules, API families, buffer/thread requirements, and known gaps. |
| Evidence | Commands, test-suite revision/results, and any upstream deviations. |
| Decision | `pon-rebuildable`, `portable-handle`, `cpython-worker-required`, or `unsupported`. |

This record is a future package-manager/provider artifact; this document does
not assert that such a registry already exists.

Do not silently treat `.abi3` or `cp314` as Pon-supported until these conditions
are met and the relevant binaries pass their dedicated suite.

## Implementation sequence and gates

1. **Freeze the baseline contract.** Inventory public header symbols, macros,
   family-table fields, build inputs, loader suffixes, and current tests. Add a
   generated or reviewed API inventory so changes can be reviewed as contract
   diffs.
2. **Make the Pon ABI identifiable.** Specify version negotiation, target
   metadata, explicit suffix/tag, and pre-`dlopen` rejection. Preserve the
   current bridge during migration; test old/mismatched headers and runtime
   versions.
3. **Harden object and lifetime evidence.** Add C layout probes, type-twin
   identity tests, borrowed/new-reference tests, pin/root tests with forced GC,
   callback/re-entrancy, and module initialization failure cases.
4. **Build a package qualification corpus.** Choose a small dependency set
   based on OMP2's actual Python imports. For each, record source build,
   extension API features used, native dependencies, test commands, failures,
   and target platforms. Do not begin with a broad compatibility percentage.
5. **Evaluate a portable ABI.** Prototype one HPy Universal extension and
   compare its object/lifetime contract and build tooling with the Pon C API.
   Decide only after the Tier 1 contract is stable.
6. **Keep CPython ABI work evidence-driven.** If real OMP2 dependencies require
   `abi3` binaries, prepare a separate feasibility ADR and test representative
   binaries/symbols before implementation. Otherwise retain CPython as a
   worker fallback.

### Acceptance gates

- Every admitted extension is tied to a specific Pon ABI identity, target, and
  package version.
- Unsupported CPython binaries are rejected before `PyInit_*` with a clear
  reason; renaming a binary cannot bypass the rule.
- C layout/ownership/thread tests run for each supported target and match
  documented behavior.
- Package-level tests demonstrate the declared capability; no package is
  inferred supported from a generic smoke extension.
- JIT/AoT and pure-Python behavior remain unchanged by the C extension layer.
- An OMP2 provider can report `pon-rebuildable`, `CPython-worker-required`, or
  `unsupported` and route it without changing OMP2's core IR contracts.
