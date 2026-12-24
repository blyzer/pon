# C versus Rust for pon

## Short answer

Use Rust for the implementation. Use C-compatible ABI declarations at the
boundary where embedders, native extensions, generated code, or platform tools
need a stable language-neutral calling convention. The repository's design
already points to that split; it does **not** support replacing the runtime
with C as the better default.

## Why Rust matches the declared intention

Observed in this checkout:

- The README describes a JIT/AoT native compiler with no interpreter or
  bytecode, one shared IR, Cranelift backends, a custom GC, tiering, OSR, and a
  byte-exact CPython differential contract.
- `pon-runtime` owns raw object pointers, exception sentinels, thread state,
  stack maps, inline-cache metadata, and native-module implementations.
- `pon-gc` owns allocation, tracing, write barriers, finalization, and
  stop-the-world handshakes.
- `pon-abi` explicitly calls itself a stable ABI façade and exposes version and
  layout constants.
- `pon-runtime/include/pon_capi/runtime.h` is a real checked-in C header. It
  defines `PyPonCapiRuntime`, a function-table compatibility surface for
  interpreter/thread state, capsules, imports, frames, code objects, context
  variables, and related runtime services. `runtime_inline.h` documents the
  no-GIL compatibility behavior.

Those are precisely the parts where Rust's ownership model, enums, pattern
matching, checked integer/layout work, concurrency primitives, and tooling
reduce accidental memory and state bugs while retaining native performance.
The project does use `unsafe` where raw pointers and FFI require it, but the
unsafe surface is concentrated and documented instead of making all code
equally unchecked.

## Why C still matters

C is the right *boundary language* for several compatibility reasons:

- `extern "C"` gives generated code and non-Rust embedders a conventional ABI.
- CPython extensions and existing native libraries already speak C ABI.
- C headers are easy for C, C++, Zig, and many dynamic loaders to consume.
- A C ABI can hide Rust crate layout and ownership details behind opaque handles,
  explicit sizes, version probes, and NULL/error conventions.

That is consistent with the current code: the runtime exports C-callable Rust
functions, the helper table names symbols and parameter shapes, `pon-abi`
publishes layout/version metadata, and the checked-in C header keeps the
CPython-extension surface source-compatible. It is not evidence that the
runtime should be implemented in C.

## Recommendation for `runtime.h`

The existing file should remain a carefully versioned compatibility façade, not
a second implementation of runtime behavior. Its function-table shape already
uses an append-only expansion rule. Keep stable C-facing items such as:

- `PON_ABI_VERSION_MAJOR/MINOR` and a compatibility probe;
- opaque `PonObject`/`PonType` handles where possible;
- fixed-width integer types and explicit pointer ownership rules;
- exported helper declarations whose names match `HELPERS`;
- error/NULL-sentinel rules and thread attach/detach requirements;
- layout constants only where generated code truly needs them.

Avoid exposing Rust enums, `Vec`, `String`, trait objects, Rust references,
unwinding, or private struct fields. Do not make C callers responsible for
Rust allocation or GC invariants unless the contract explicitly provides a
safe retain/release or root-registration operation.

## Decision table

| Concern | Preferred implementation | Reason |
| --- | --- | --- |
| Parser/lowering/IR | Rust | Rich typed transformations and shared invariants |
| Cranelift integration | Rust | Native API and existing crate ecosystem |
| Object model/GC/thread state | Rust + focused `unsafe` | Memory/state safety is central to correctness |
| CPython extension compatibility | C ABI over Rust | Existing ecosystem contract |
| Generated-code helper calls | C calling convention | Stable symbol and calling convention |
| Public embedder API | C-compatible façade, ideally generated | Cross-language reach and ABI stability |

