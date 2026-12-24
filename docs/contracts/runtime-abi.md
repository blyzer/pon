# Pon generated-code runtime ABI contract

This contract describes the native helper boundary used by Pon-generated code
and runtime embedders. It is separate from the CPython-named extension API in
[`capi.md`](capi.md). The implementation sources are
`pon-runtime/src/abi.rs`, `pon-runtime/src/object.rs`, and
`pon-abi/src/lib.rs`.

## Boundary

Both JIT and AoT generated code call the Pon runtime helper set. `pon-abi`
re-exports the relevant Rust types, helper declarations, layout constants, and
version identifiers; it contains no runtime implementation. It does not
version `PyPonCapi` and does not make CPython binaries compatible.

The internal value boundary is pointer-shaped (`*mut PyObject`), but not every
bit pattern is a heap pointer: tagged small integers are immediate values
carried through that slot. Code must follow the tag helpers and must not
dereference an immediate value. The common heap-object header contains Pon's
type pointer and GC metadata, not CPython's reference-count field.
See the [value representation contract](value-representation.md) for the
current tag patterns, range, and helper-normalization rules.

## Error and call behavior

- Runtime helpers use their documented return values and pending thread-state
  error to report failures; object-returning operations commonly use `NULL`.
- Callers must check the documented sentinel/error combination before using a
  result. A sentinel by itself is not a complete error policy.
- Rust panics or unwinding must not cross an exported C ABI boundary.
- JIT and AoT implementations must preserve the same helper semantics and
  runtime error behavior.
- The current `pon-abi` version and layout constants are defined in source;
  consumers must not infer stability from a matching struct name or from the
  separate C-extension header.

## Change rules

1. Add or change helper declarations and implementations together, keeping the
   helper table and generated-code call sites consistent.
2. If a public layout or symbol changes, update the version/layout façade and
   its tests according to `pon-abi/src/lib.rs`.
3. Cover sentinel, pending-error, and panic-boundary behavior in tests.
4. Exercise a helper through both JIT and AoT when both generate or consume the
   changed operation.
5. Keep C-extension ABI changes in the separate
   [native C-extension contract](capi.md); do not conflate its
   `PyPonCapi` table with the generated-code helper ABI.

The source code, not this summary, defines the exact helper signatures and
current ABI version. This document does not promise a stable external ABI
beyond the compatibility check explicitly implemented by the version façade.
