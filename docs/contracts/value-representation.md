# Pon value representation contract

This contract describes tagged immediate integers in the pointer-shaped value
slots shared by compiled code and runtime helpers. It is an internal Pon value
convention, not the CPython object layout or the Pon C-extension ABI. Sources:
`pon-runtime/src/tag.rs`, `pon-runtime/src/object.rs`,
`pon-codegen/src/baseline/number.rs`, and `pon-gc/src/lib.rs`.

## Current representation

The compiled-code helper ABI carries values in `*mut PyObject`-shaped slots.
The bits in a slot are not necessarily a dereferenceable pointer:

| Low bits | Meaning | Rule |
| --- | --- | --- |
| `..0` (`00` under `TAG_MASK`) | Heap pointer or `NULL` sentinel | Heap objects have the low tag bits clear. `NULL` must be handled under the helper's sentinel contract before dereference. |
| `..1` | Immediate small integer | Encode as `(value << 1) | 1`; decode by arithmetic right shift by one. This includes both low-two-bit patterns `01` and `11`. |
| `10` | Reserved immediate tag | Not produced as a value today; it is not a heap pointer. |

The representable immediate range is `[-2^62, 2^62 - 1]`. Heap object
alignment must provide at least two clear low bits; the current allocator uses
16-byte alignment. The runtime currently uses no immediate-float representation:
Python floats remain heap objects.

The baseline code generator emits an immediate for an in-range integer literal
on 64-bit targets. Values that do not fit use the runtime integer path; this
does not claim that every Python integer operation avoids boxing. Helpers that
accept tagged values must either implement an explicit immediate fast path or
normalize the value before accessing object fields. Normalization can allocate
and fail, so it must preserve the helper's return-sentinel and pending-error
contract.

## Required invariants

- Tagged values are provenance-free bit patterns: never dereference them, pass
  them to a heap-only operation, or treat them as independently owned objects.
- Check the documented `NULL`/error sentinel before interpreting a slot as a
  Python value. In particular, `is_heap(NULL)` is true by the low-bit test and
  is not permission to dereference it.
- The runtime, code generator, GC root filtering, and helpers must agree on the
  tag mask and heap pattern. A tagged or reserved pattern must never be treated
  as a heap root.
- If a helper needs a real object, use the tag-aware normalization path before
  reading `ob_type` or other object fields; on allocation failure, preserve its
  declared error sentinel.
- Keep this helper-ABI representation separate from the C-extension contract.
  A `PyObject *` spelling or a matching struct name does not make these bits a
  CPython ABI value.
- Do not activate the reserved tag or add another immediate kind without
  auditing every producer, consumer, GC/root path, ABI helper, and test.

## Evidence and qualification

The focused runtime tests in `pon-runtime/src/tag.rs` cover zero and signed
boundary round trips, out-of-range rejection, heap and reserved-pattern
classification, `NULL` pass-through, helper normalization, and agreement with
the GC tag constants. `pon-codegen/src/baseline.rs` checks direct materializing
of an in-range literal. `pon-runtime/src/abi/seq.rs` also guards that
`sequence_to_vec` rejects a tagged small integer without dereferencing it.
These tests establish representation behavior, not complete Python integer
conformance or a performance result.

Changes to this representation require the focused runtime/codegen tests and
the applicable JIT/AoT differential gates. GC-root or threading changes also
require the [GC/threading contract](gc-threading.md)'s relevant stress gate.
See [ADR 0005](../adr/0005-tagged-immediate-integers.md) for the recorded
architecture choice and its limits.
