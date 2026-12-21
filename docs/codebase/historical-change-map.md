# Historical code changes and architecture-document mapping

Snapshot: 2026-12-19. This document maps the repository's historical code and
configuration changes—including upstream-owner commits—to durable architecture
records, current contracts, and implementation designs. It groups related
commits; it is intentionally not one ADR per commit or a replacement for the
Git history.

## Scope and method

- Repository root commit: `c632c35` (`2026-06-30`).
- Upstream baseline: `upstream/main` at `d0a1717` (`2026-10-16`). The history
  contains 475 commits after the root through that baseline (476 including the
  root).
- Current feature branch: `HEAD` at `3028a2b` (`2026-12-02`), with 6 commits
  beyond `upstream/main`.
- At this snapshot, 437 upstream commits and 2 branch commits touch source or
  build/configuration files. The counts are based on unique commit IDs and the
  history available in this checkout; source paths and history continue to be
  authoritative.
- The branch's two implementation commits are `809913e` and `d7a2354`; the
  remaining branch commits in that range are documentation. Their detailed
  narrow comparison remains in the
  [branch-change audit](branch-change-audit.md).

Counts by crate overlap: one commit can touch several crates. They are useful
for showing the breadth of the code history, not for estimating independent
features or effort.

## Code-change clusters and documentation disposition

| Historical cluster | Representative commits | Current implementation area | Durable documentation |
| --- | --- | --- | --- |
| Frontend, language lowering, and shared IR | `21efc88`, `d746098`, `de3a2cc`, `3344781` | `pon-ir`, `pon-codegen`, Python 3.14 Ruff parser | [ADR 0002](../adr/0002-shared-ir-native-execution.md), [compiler/runtime design](../designs/compiler-runtime-implementation.md), [runtime ABI contract](../contracts/runtime-abi.md), and [conformance contract](../contracts/conformance.md). Individual syntax and standard-library features remain tests, not ADRs. |
| Native compilation, JIT, and AoT | `be6c0bb`, `a9ec5a9`, `49d5d29`, `2dfa1ca`, `9fe7f17`, `5f6ff08` | `pon-codegen`, `pon-jit`, `pon-aot`, `pon-aot-dynamic` | [ADR 0002](../adr/0002-shared-ir-native-execution.md), [compiler/runtime design](../designs/compiler-runtime-implementation.md), and [AoT contract](../contracts/aot.md). |
| Object representation and runtime helpers | `8a6ce54`, `95a51c2`, `a0f743a`, `bff8855`, `9874222` | `pon-runtime/src/object.rs`, `tag.rs`, `abi.rs`, `pon-abi` | [Runtime ABI contract](../contracts/runtime-abi.md); compatibility consequences are also covered by [ADR 0001](../adr/0001-extension-compatibility-tiers.md). |
| GC, roots, and no-GIL execution | `194960c`, `839d910`, `9b23739`, `e5ba737`, `1146a4f`, `62057d9`, `f05b11b` | `pon-gc`, `pon-runtime/src/thread.rs`, `stackmap.rs`, and thread state | [ADR 0003](../adr/0003-no-gil-gc-coordination.md) and [GC/threading contract](../contracts/gc-threading.md). Allocation and scan optimizations are implementation evolution, not separate decisions. |
| CPython-named native extension bridge | `901e2b7`, `a3968e9`, `852aaf3`, `a086326`, `4d2725b` | `pon-runtime/src/capi/`, `pon-runtime/include/`, bootstrap C, type twins | Existing [ADR 0001](../adr/0001-extension-compatibility-tiers.md), [C-extension contract](../contracts/capi.md), and [compatibility design](../designs/native-extension-compatibility.md). |
| Package resolution and artifact building | `233d0af`, `0aaeeba`, `d23b747`, `2706a3e`, `283ff9d` | Historical `pon-pm`/CLI, now `pon/src/{index,resolve,install,wheel,sdist}` | [Package-manager design](../designs/package-manager.md), [source-distribution build contract](../contracts/package-building.md), and [workspace map](workspace-map.md). |
| Differential tests, floors, benchmarks, and stress | `04853a2`, `e2bcbf5`, `5794d75`, `3360a6c`, `666b30c` | `pon-conformance`, floor JSON, corpus/target fixtures, `scripts/gate.sh` | [ADR 0004](../adr/0004-ratcheted-differential-conformance.md) and [conformance contract](../contracts/conformance.md). |
| Small fixes, tests, toolchain/CI, and module-by-module parity growth | Numerous commits across the workspace | Runtime/native modules, manifests, tests, target fixtures, and CI | Covered by the owning contract and regression evidence. These changes do not create an ADR unless they establish a durable cross-cutting choice. |

The groups cover the upstream source/configuration commits by the owning
workspace areas: `pon-runtime`, `pon-ir`, `pon-codegen`, `pon-jit`, `pon-aot`,
`pon-gc`, `pon-abi`, the package-manager crates, and `pon-conformance`, plus
their fixtures, manifests, and gate scripts. A change touching multiple areas
appears in more than one historical cluster where its architectural concern
crosses boundaries.

## Working-tree implementation follow-up (2026-12-20)

The following source changes are present in the working tree after the
2026-12-19 committed-history snapshot above. They are uncommitted and therefore
are not included in its commit counts or attributed to a commit author.

| Current source delta | Observed behavior | Documentation disposition |
| --- | --- | --- |
| `pon-runtime/src/native/os.rs`, `native/posix.rs`, and `native/sysconfigdata.rs` | Add fd-relative host filesystem operations, `os`/`posix` capability publication, `stat_result` sequence behavior, and read-mode buffered `os.popen`. | [Native OS/POSIX contract](../contracts/native-os-posix.md) and [implementation map](../designs/native-os-posix.md); no new ADR because this records current implementation and limits, not an evidenced cross-platform guarantee. |
| `pon-conformance/src/full.rs`, `suite.rs`, and CPython-backed gate entry points | Prime the installed CPython oracle's build configuration before loading vendored `sysconfig` sources, so platform capability guards use the oracle binary's `HAVE_*` values; preflight now requires `python3.14` to report exactly 3.14.0 before comparisons. The previous host runtime was 3.14.8, which the new guard rejects. | [Conformance contract](../contracts/conformance.md) and [implementation map](../designs/native-os-posix.md#oracle-metadata-and-vendored-tests), distinguishing oracle build-metadata priming from exact-version validation. |
| `pon-runtime/src/abi/seq.rs` | Add a regression that rejects tagged integer `34` as a sequence without dereferencing an immediate value. | Existing [value-representation contract](../contracts/value-representation.md) and [runtime ABI contract](../contracts/runtime-abi.md); no new architectural decision. |
| `pon-runtime/src/abi.rs` and `pon-runtime/src/capi/err.rs` | Resolve the active module filename and use it with the current source line for C-API warning attribution when available. | Existing [C-extension contract](../contracts/capi.md); warning location is a behavior detail within the existing boundary. |

## What should and should not become an ADR

The durable records are deliberately few:

- The shared source IR and native execution modes are one architectural
  choice, even though hundreds of commits add operations to that path.
- No-GIL execution and explicit GC/thread coordination are one cross-cutting
  runtime direction; allocator and root-scanning refinements belong in the
  current contract or implementation history.
- Ratcheted CPython differential evidence is a test-policy decision; every
  corpus addition or threshold adjustment is not an ADR.
- Native extension compatibility already has a separate boundary ADR. Package
  builds, individual Python features, native modules, bug fixes, benchmarks,
  and code cleanup belong in contracts, designs, tests, or the Git history.

Historical commit messages establish sequence and implementation intent only
to the extent stated in those messages. Where a rationale was not preserved,
the linked ADRs label themselves retrospective and avoid presenting an
inferred trade-off as a quote or explicit upstream decision.

## Documentation index

- [Architecture decisions](../adr/README.md)
- [Implementation designs](../designs/README.md)
- [Runtime and package contracts](../contracts/README.md)
- [Codebase guide and diagrams](README.md)