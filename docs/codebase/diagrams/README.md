# Code diagrams

These diagrams describe the implementation in this repository. They are not
generic Python or compiler diagrams: every major node is anchored to a crate,
module, or symbol that can be opened in the source tree.

The checked-in SVG sheets use the same editorial blueprint language as
`assets/architecture.png`: cream grid, source-path labels, blue data-flow
arrows, and orange native outputs. The older `.dot` files remain useful as
machine-readable relationship sketches; the SVG sheets are the presentation
artifacts used by the guide.

## Reading order

1. `frontend-ir.svg` follows source text through Ruff AST, desugaring, lowering,
   PON IR, and the inspection seam.
2. `execution-tiers.svg` follows the shared IR through baseline/optimizing
   codegen, JIT/AoT, and native execution.
3. `runtime-gc.svg` shows generated calls reaching the Rust runtime, object
   model, thread state, Green Tea GC, and C headers.
4. `package-proof.svg` shows CLI/package-manager execution and conformance
   evidence.

The source paths in the diagrams are deliberately more important than the
visual styling. When a symbol moves, update the sheet and the corresponding
textual inventory in `workspace-map.md`.
