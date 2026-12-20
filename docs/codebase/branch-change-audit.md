# Code-change audit against upstream

Snapshot audited on 2026-12-19. The comparison is this checkout's committed
code against `upstream/main` at `d0a1717` (`chore: added mit license`). It
covers the source-code delta only; the working tree's README, conformance
metadata, architecture docs, diagrams, and unrelated untracked artifacts are
not code changes in this audit. For the upstream owner's implementation
history and the broader code-to-architecture mapping, see the
[historical code-change map](historical-change-map.md); this file remains the
narrow branch-delta audit.

## Inventory

| Source change | Observed effect | Documentation disposition |
| --- | --- | --- |
| `pon-runtime/src/capi/object_.rs` — remove three private, unused `Py_buffer` request-mask constants | No exported symbol, header layout, or implemented buffer operation changes. | No ADR or contract change; the [C API contract](../contracts/capi.md) remains accurate. |
| `pon-runtime/src/import.rs` — gate `source_module_search_locations` with `#[cfg(test)]` | The helper is available only to its unit test; production import behavior is unchanged. | Test-only implementation detail; no runtime contract change. |
| `pon/src/sdist/build.rs` — pass fixture permission as an argument and make the helper test-aware | Tests enable the exact Flit fixture path without reading or mutating process-global environment; non-test builds still require the explicit environment gate. | Captured in the [source-distribution contract](../contracts/package-building.md). |
| `pon/src/cli.rs` and `pon/src/sdist/mod.rs` — remove test `EnvGuard` mutations | Fixture install tests no longer race by changing shared process environment. | Captured in the source-distribution contract; no package-manager behavior change. |

These changes are represented by commits `809913e` (`fix(runtime): remove
unused build declarations`) and `d7a2354` (`test: remove flaky fixture bridge
environment race`). No production language semantics, public C API, generated
code ABI, or native-extension compatibility tier changed in this delta.

## Documentation mapping

- [ADR 0001](../adr/0001-extension-compatibility-tiers.md) remains the
  architectural decision: keep Pon's object model and qualify extensions by
  evidence. The audited edits do not introduce a new architectural choice, so
  no additional ADR is warranted.
- The [native-extension compatibility design](../designs/native-extension-compatibility.md)
  describes the separation between building an artifact and qualifying its
  runtime ABI.
- The [Pon C-extension contract](../contracts/capi.md) remains the normative
  source for the native extension boundary.
- The [source-distribution build contract](../contracts/package-building.md)
  records the current PEP 517 flow and exact test-fixture exception.

## Scope note

This is a point-in-time audit, not a changelog for future commits. Re-run the
comparison against the then-current `upstream/main` when the branch receives
additional implementation changes.