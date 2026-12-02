# Code diagrams

These diagrams describe the implementation in this repository. They are not
generic Python or compiler diagrams: every major node is anchored to a crate,
module, or symbol that can be opened in the source tree.

The editable sources are Graphviz `.dot` files. The checked-in SVGs are the
reviewable renderings used by the guide. Regenerate them from the repository
root with:

```sh
for diagram in docs/codebase/diagrams/*.dot; do
  dot -Tsvg "$diagram" -o "${diagram%.dot}.svg"
done
```

## Reading order

1. `pipeline.svg` follows one module from Ruff's AST through PON IR,
   baseline/optimizing codegen, JIT or AoT, and native execution.
2. `runtime-boundary.svg` shows how generated code reaches the Rust runtime,
   GC, thread state, and the C-compatible extension surface.
3. `workspace-ownership.svg` shows which crate owns each architectural concern
   and where the main source seams are.

The source paths in the diagrams are deliberately more important than the
visual styling. When a symbol moves, update the `.dot` source and regenerate
the SVG in the same change.
