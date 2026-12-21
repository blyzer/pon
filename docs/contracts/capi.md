# Pon native C-extension contract

This document describes the current C-facing extension boundary in this
checkout. It is intentionally not a CPython ABI claim. The source of truth is
`pon-runtime/include/Python.h`, the family headers under
`pon-runtime/include/pon_capi/`, and `pon-runtime/src/capi/`.

## Compatibility statement

Pon supports a growing subset of CPython-named C API operations for native
extensions **rebuilt against Pon's headers and bootstrap**. Such an extension
uses Pon's custom function-table ABI and Pon runtime objects. It must not be
described as a CPython binary extension, stable-ABI (`abi3`) module, or
drop-in `libpython` consumer unless a separate contract and qualification suite
establish that claim.

| Compatibility question | Current answer |
| --- | --- |
| Python source imports? | Available subject to Pon's language/runtime conformance. |
| C extension source rebuilt against Pon? | Supported through the current Pon C API subset; qualify each module and operation. |
| Existing CPython-specific `.so`/`.pyd` binary? | Not established; do not assume loadability from its suffix. |
| CPython `abi3` binary? | Not established; Pon does not claim CPython's stable binary ABI. |
| Extension using Pon's internal generated-code ABI? | A separate contract; not the C-extension API. |

## Object and type boundary

The runtime's `PyObject` is an alias for `PyObjectHeader`. Its first words are
Pon's runtime type pointer and GC metadata; there is no CPython `ob_refcnt`.
`Python.h` gives rebuilt extensions the corresponding Pon-specific
`PyObject` shape (`ob_type` plus `gc_meta`). This is not a compatibility
wrapper around an arbitrary CPython allocation and does not make the pointer
layout interchangeable with CPython's.

Built-in and extension-defined `PyTypeObject` values have a foreign-facing
representation. `Py_TYPE()` routes through the C API to return the relevant
foreign type twin; direct reads of `ob_type` are unsupported. Foreign type
statics registered by `PyType_Ready` are mapped back to Pon runtime types at
the boundary. The twin registry and its publication rules are implemented in
`pon-runtime/src/capi/twin.rs`.

`Py_INCREF`/`Py_DECREF` dispatch through the core function table and pin/unpin
objects for Pon's tracing GC. They do not update a CPython reference-count
field. `Py_REFCNT()` intentionally reports a conservative value (`2`) so
extensions do not infer uniqueness from it. C-held references must follow the
Pon pinning contract; the pin set is exposed to the collector as roots.

Some CPython-named structures in `Python.h` are compile-time compatibility
shapes only. For example, the Unicode layout declarations are not Pon's live
string layout; extensions must use the provided accessor functions rather
than dereference those fields. Cython fast paths that assume CPython internals
are explicitly disabled where the header can do so. Header presence is not a
guarantee that every CPython-private field is meaningful.

## Function-table and binary contract

`PyPonCapi` is an `#[repr(C)]` hub of family-table pointers: core, errors,
numbers, strings, containers, runtime, objects, and type objects. C inline
wrappers dispatch through these tables. The extension links
`pon_capi_bootstrap.c` (and the argument-parser support source when required),
which owns local built-in type-twin globals and exports `PyPon_SetCapi`.

At load time, the bootstrap checks the aggregate `PyPonCapi.size` against the
header it was compiled with, registers its local twins, and stores the table
pointer. Several family headers specify append-only expansion, and the hub
documents that new family pointers are appended rather than reordered; the
aggregate size check is an exact layout-drift guard, **not** a major/minor
negotiation protocol. Rebuilt modules must use a matching Pon
header/bootstrap/runtime.
Before publishing a reusable external extension ABI, define explicit ABI
version fields and prefix/compatibility rules; do not infer them from
`pon-abi`.

`pon-abi`'s `ABI_VERSION` is for the generated-code/runtime embedder façade.
It is a separate ABI from `PyPonCapi`; its current major/minor values do not
version CPython-named extension functions or make the C API table stable across
Pon releases.

## Loading and initialization

The current path is:

1. The import machinery chooses a candidate path using
   `capi::extension_suffixes()`.
2. `load_extension_module` calls `dlopen` with `RTLD_NOW | RTLD_LOCAL`.
3. It resolves and calls `PyPon_SetCapi`, which checks the table size and
   registers the extension's local type twins.
4. It resolves and calls `PyInit_<module>`; registered multi-phase module
   definitions take the separate create/exec path.
5. Successfully loaded library handles are retained by the runtime.

The current suffix list includes Pon and CPython-looking suffixes on some
platforms (`.pon.so`, `cpython-314`, `.abi3.so`, and `.so`). Suffix discovery
does not validate the binary ABI. The runtime-specific `PyPon_SetCapi`
handshake is the actual requirement for the current bridge, and a CPython
binary is not made compatible by renaming it. Today the loader invokes
`dlopen` before resolving that handshake; future package-admission work should
reject unqualified ABI tags before loading machine code and use an explicit
Pon build identity.

Errors follow the C API boundary: operations return the documented sentinel
(commonly `NULL` or `-1`) and set Pon thread-state error information. Rust
panics must not cross C function boundaries. The runtime's no-GIL model is
also explicit: `PyGILState_*`/thread-state compatibility calls do not provide
mutual exclusion. Extensions that require the GIL as a lock are not qualified
by source compilation alone. This is not a claim that arbitrary native
extensions are thread-safe or that no-GIL hardening is complete; concurrent
package support requires its own tests.

`PyErr_WarnEx` routes through the Python `warnings` module. When an active
module context provides `__file__`, Pon uses `warnings.warn_explicit` with that
filename and the current runtime source line; calls without a Python frame use
the synthetic `<sys>:0` location. Otherwise the ordinary `warnings.warn`
stack-level path is used. This is source-location attribution for Pon's
current C-API bridge, not evidence of broader CPython warning-ABI compatibility.

## Claims and qualification gates

A package may be called **Pon-rebuildable** only when its source build uses
Pon's headers/bootstrap, the loader handshake succeeds, and the package's
declared API paths pass the package-level tests below. Record the package
version, source revision, target triple, compiler, Pon ABI identity, and test
result. Do not infer support for NumPy, SciPy, pandas, PyTorch, PyO3, Cython,
or another ecosystem package from a small C fixture or a matching extension
suffix.

| Gate | Required evidence |
| --- | --- |
| Layout | C `sizeof`/`offsetof` probes match the selected Pon header contract on each target; no CPython binary is used as the probe. |
| Loader | Positive Pon-built module; negative missing/wrong Pon handshake; initialization and multi-phase module cases; errors happen before `PyInit_*` when ABI is rejected. |
| Ownership | Borrowed/new references, `Py_INCREF`/`Py_DECREF`, GC pin/unpin, forced collection, and identity checks. |
| Behavior | API-specific argument parsing, exceptions, mutation, type/subclass dispatch, callbacks, and cleanup tested against CPython where behavior is specified. |
| Memory protocols | Buffer acquisition/release, aliasing, writable/read-only behavior, and lifetime under GC; separately test any Arrow/DLPack contract. |
| Threads | No-GIL behavior and GC/thread stress; explicitly reject assumptions that a no-op GIL API serializes access. |
| Packaging | Pon-specific wheel/build identity and resolver admission; prove CPython `cp314`/`abi3` artifacts are not silently advertised as Pon-compatible. |
| Package | Exact source build and smoke/conformance suite for each named package and supported target. |

The in-process extension boundary executes native code with the process's
privileges. It is not a sandbox. OMP2 should continue to apply its supervised
process boundary for extension isolation and use a CPython worker when a
package requires CPython's unimplemented ABI.
