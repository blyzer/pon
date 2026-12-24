# 0001 — Keep extension compatibility outside the core object model

- Status: Accepted
- Date: 2026-12-19

## Context

Pon already has a source-recompiled C-extension bridge. Extensions compile
against `pon-runtime/include/Python.h`, link the Pon bootstrap sources, receive
Pon function tables through `PyPon_SetCapi`, and enter through `PyInit_*`.
That bridge uses Pon objects and GC; it is not CPython's binary ABI.

In particular, Pon's internal `PyObjectHeader` and the C header's `PyObject`
use Pon's `ob_type`/`gc_meta` header shape, not CPython's reference-count/type
header. The C API maps `Py_INCREF`/`Py_DECREF` to GC pinning and reports a
conservative `Py_REFCNT`; type identity crosses through foreign
`PyTypeObject` twins. A C-compatible struct declaration alone cannot make an
existing CPython extension binary safe to load.

The extension compatibility problem has four independent dimensions:

| Dimension | Question |
| --- | --- |
| Object compatibility | Can C-facing values represent and preserve Pon object identity/lifetime? |
| API compatibility | Are the required functions, macros, types, and protocols available? |
| ABI compatibility | Do compiled callers agree on layouts, symbols, calling conventions, and initialization? |
| Behavioral compatibility | Do errors, ownership, mutation, buffers, threading, and edge cases match what the package expects? |

The X2 repository demonstrates the value of splitting these claims into
focused contracts, ADRs, and binary qualification suites. Its implementation
cannot be transplanted: X2's object model, interpreter, C API, build identity,
and GC differ from Pon's.

## Decision

1. **Keep Pon's native object model and GC authoritative.** Compatibility
   adapters live at explicit boundaries; CPython's reference-counted object
   model must not become a mandatory internal representation.
2. **Name the existing surface accurately:** it is the Pon C-extension
   compatibility API for extensions rebuilt against Pon's headers and
   bootstrap, with package/API coverage established individually. It is not a
   CPython binary ABI, `abi3` implementation, or promise that any CPython wheel
   is loadable.
3. **Treat compatibility as evidence-backed tiers.** Pure-Python/Rust-native
   functionality and Pon-header source builds are distinct from a portable
   handle ABI, CPython Limited-API binaries, and a separate CPython worker.
   Each tier has its own admission policy and conformance evidence; a filename
   suffix is not evidence of compatibility.
4. **Do not add a generic `CompatPyObject` wrapper as the first step.** Pon
   already exposes a custom `PyObject` header to rebuilt extensions. If a
   future binary bridge needs CPython-facing objects, use a separately designed
   wrapper/handle layer with explicit identity, rooting, and mutation rules;
   do not change the core object layout to imitate CPython by default.
5. **Do not promise `abi3` or full CPython ABI loading until qualified.** A
   future limited-API or HPy path requires an explicit runtime ABI handshake,
   symbol/layout coverage, loader admission rules, package tests, and documented
   limitations. OMP2 may route packages that require CPython's ABI to its
   supervised CPython worker instead of expanding Pon's core.
6. **Adopt X2's verification discipline, not its runtime architecture.** Use
   focused ADRs for observable deviations, compile-time layout probes, native
   extension fixtures, explicit unsupported-ABI errors, and per-package
   qualification. Evaluate optimization ideas in Pon's IR/codegen and only
   after profiling.

## Consequences

- Existing source-recompiled extensions continue to use Pon's function tables
  and GC integration; the C shim remains optional and does not change ordinary
  Python or AoT execution.
- A Pon extension build identity and package-tag policy must be made explicit
  before third-party wheel installation can be described as safe. Current
  suffix discovery is not a substitute for that policy.
- `HPy`, CPython Limited-API/`abi3`, buffer interoperability, and native
  package replacements remain separate evaluation paths, not implied support.
- Tests must distinguish source compilation against Pon from loading an
  already-built CPython binary. Passes in one do not establish the other.
- A successful PEP 517 sdist-to-wheel build is artifact-level evidence only; it
  does not qualify a contained native module against Pon's C API. Wheel build
  and installation checks remain separate from ABI and package behavior tests.
- The full implementation sequence and gates are in the [compatibility
  design](../designs/native-extension-compatibility.md) and [project
  plan](../ways-of-work/plan/native-extension-compatibility/project-plan.md).

## Alternatives considered

- **Make Pon's core `PyObject` match CPython.** Rejected: the object header is
  only one part of API, ABI, and behavior; changing it would couple the core
  object model and GC to CPython constraints without making arrays, types,
  buffers, symbols, or extension initialization compatible.
- **Claim `abi3` from opaque `PyObject` alone.** Rejected: opacity reduces
  direct layout dependencies but does not supply the stable symbol set,
  semantics, module initialization, thread-state behavior, and package
  qualification expected by those binaries.
- **Implement the full CPython ABI in-process.** Deferred: the cost and
  compatibility burden are much larger than the current Pon-specific source
  bridge, and OMP2 already has a process boundary suitable for a CPython
  fallback.
- **Use HPy as the universal extension API immediately.** Deferred: it is a
  promising handle-based direction for new/rebuilt extensions, but it requires
  Pon-side runtime support and package ports; it does not make existing
  CPython extensions compatible automatically.
