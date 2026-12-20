# 0005 — Tagged immediate integers in pointer-shaped value slots

- Status: Accepted (retrospective record of the implemented representation)
- Date: 2026-12-19

## Context

The runtime helper ABI carries values in pointer-shaped `*mut PyObject` slots,
but an in-range small integer may be encoded directly in those bits. The
representation is shared by the runtime, generated code, helper entry points,
and GC root filtering. It is distinct from both the object header and the
CPython-named C-extension interface.

The checked-in code establishes the representation and its constraints. The
available source does not preserve a complete original rationale, so this
retrospective record does not attribute an unrecorded trade-off or motivation
to the upstream author.

## Decision

1. Keep the current small-integer immediate convention internal to Pon's
   pointer-shaped compiled-value/helper ABI: encode `v` as `(v << 1) | 1` for
   the signed 63-bit range `[-2^62, 2^62 - 1]`.
2. Keep heap pointers distinguishable by their clear low tag bits and preserve
   `10` as a reserved non-heap pattern. Tagged values are bit patterns, not
   pointers, and must never be dereferenced or treated as GC roots.
3. Require a tag-aware fast path or normalization before a helper reads an
   object's fields. Preserve `NULL` and pending-error sentinel rules ahead of
   any pointer/value interpretation.
4. Keep this convention separate from the CPython C ABI. It does not change
   Pon's object header to CPython's `PyObject` layout and does not qualify
   existing CPython extension binaries.
5. Treat other immediate kinds, including floats, as separate decisions; the
   reserved tag is not permission to introduce them without a full consumer
   and GC audit.

## Consequences

- The runtime, codegen, GC, and helper contracts must agree on tag bits,
  alignment, range, and normalization behavior.
- Out-of-range integers and operations requiring a concrete object retain the
  boxed `PyLong` path; the representation alone does not establish that all
  integer operations are allocation-free.
- A tag change requires focused representation tests and the applicable JIT,
  AoT, GC-root, and C-extension boundary checks.
- The exact current representation and test limits are in the
  [value representation contract](../contracts/value-representation.md).

## Evidence and implementation map

- `pon-runtime/src/tag.rs` defines tag masks, range, encode/decode, helper
  normalization, and boundary/classification tests.
- `pon-codegen/src/baseline/number.rs` emits in-range integer literals as
  tagged values on 64-bit targets; `pon-codegen/src/baseline.rs` tests the
  generated literal bits.
- `pon-gc/src/lib.rs` owns allocation alignment and GC tag filtering; its
  constants are checked against the runtime tags.
- `pon-runtime/src/object.rs` and `pon-runtime/src/abi.rs` define the
  pointer-shaped runtime object/helper boundary.
- The [runtime ABI](../contracts/runtime-abi.md),
  [GC/threading](../contracts/gc-threading.md), and
  [C-extension](../contracts/capi.md) contracts describe adjacent boundaries.
