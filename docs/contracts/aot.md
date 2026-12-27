# Pon ahead-of-time build contract

This contract records the current AoT build behavior. Source is authoritative
in `pon-aot/src/`, `pon-aot-dynamic/src/`, and the CLI build command. See
[ADR 0002](../adr/0002-shared-ir-native-execution.md) for the shared
execution-mode decision.

## Compilation and reachability

- AoT compiles the entry module and the statically discovered module import
  closure. The closure is module-based, not a Python call-graph tree shake;
  lowered functions in a reachable module remain available to the backend.
- Each selected source module is compiled to native object code and linked
  with Pon's runtime archive into a target executable.
- `--opt` with `PON_OPTIMIZE=1` in the environment selects typed AoT lowering
  when available; uncovered functions fall back to baseline lowering. Without
  that variable `--opt` prints a note and has no effect, because typed lowering
  still miscompiles some ordinary code.
- Dynamic imports are not followed as static edges. Runtime module roots are
  included best-effort and can be skipped if they cannot be lowered or violate
  dynamic-code policy.
- A skipped runtime-root module produces a warning; the build can still
  succeed, but a later import can fail unless that module is supplied through
  `PONPATH`.

## Dynamic-code policy

Ordinary AoT links `libpon_runtime.a` and does not promise availability of
`compile`, `eval`, `exec`, or `ast.parse`, or imports of Python source created
after the build. `--allow-dynamic` explicitly selects
`libpon_aot_dynamic.a`, even when no dynamic-code sink is visible in the static
closure. That archive installs parser/JIT and source-module-loader hooks before
runtime entry, so runtime-created pure-Python modules can be compiled when
imported. Dynamic-code and runtime source-import support are optional build
capabilities with additional runtime cost, not automatic properties of every
AoT binary.

## Link and portability limits

The runtime is statically linked, but the system linker may still require
platform libraries and toolchain support. A native executable is target- and
platform-specific; a successful build on one target does not establish parity
or availability on another target. The build does not guarantee that all
third-party packages, native extensions, or dynamically imported modules are
embedded.

## Qualification

- Inspect reachability warnings and dynamic-code requirements when a build
  succeeds with omitted modules.
- Test the default and dynamic-enabled modes independently.
- Run the AoT parity floor for semantic evidence; a successful link is only
  build evidence.
- Read the [AoT parity triage](../designs/aot-parity-triage.md) when a report
  contains runtime failures or refusals; do not convert either category into a
  passing floor without resolving or explicitly scoping the behavior.
- Keep package installation and C-extension qualification separate from
  executable construction; see the
  [source-distribution build contract](package-building.md) and
  [C-extension contract](capi.md).