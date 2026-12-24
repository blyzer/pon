# Pon source-distribution build contract

This document records the current source-distribution (`sdist`) build behavior
in `pon/src/sdist/`. It describes what the package manager attempts; it does
not promise that every PEP 517 backend or native extension can be built or run.

## Standard build path

`pon install` handles an sdist by building a wheel and then passing that wheel
through the ordinary wheel installer. The current builder:

1. Accepts `.tar.gz` and `.zip` source archives and checks that the archive's
   normalized distribution name matches the resolved package.
2. Hashes the sdist and reuses a cached built wheel only after validating its
   wheel compatibility.
3. Unpacks the archive, locates its project root, and reads the PEP 517 build
   system from `pyproject.toml` (or uses Pon's default build-system values).
4. Creates a separate managed build environment, installs declared build
   requirements, invokes `get_requires_for_build_wheel`, installs the dynamic
   requirements, and invokes `build_wheel`.
5. Requires exactly one produced wheel, validates its wheel tags, and caches
   the result before installation.

Unsupported or unavailable build backends fail with a classified artifact
error; this is not evidence that the package's runtime dependencies or native
extensions are compatible with Pon.

## Flit fixture bridge

The builder has a deliberately narrow fast path for the repository's Flit test
fixture. It applies only when all of the following match:

- build backend: `flit_core.buildapi`;
- normalized distribution name: `pon-flit-fixture`;
- version: `0.1.0`;
- bridge permission: enabled for the current build.

The bridge directly materializes a pure-Python `py3-none-any` wheel from the
fixture's single `src/<package>/__init__.py` package layout. It does not invoke
Flit and is not general Flit backend support.

In Rust test builds (`cfg(test)`), the bridge permission is enabled by the
test-only helper. This keeps fixture tests independent of process-wide
environment mutation. In non-test builds, the exact fixture path additionally
requires `PON_TEST_ALLOW_FIXTURE_BRIDGE` to be present in the environment. That
variable is a narrow fixture override, not a supported package-build setting
for arbitrary projects.

## Boundary from native-extension compatibility

Building an sdist into a wheel and accepting that wheel's platform tags do not
establish that a contained native module uses Pon's C API correctly. Native
extensions rebuilt against Pon must separately satisfy the
[C-extension contract](capi.md), including the matching Pon header/bootstrap,
`PyPonCapi` handshake, and package-level qualification evidence. CPython
`cp314` and `abi3` binaries are not made compatible by being built, cached, or
renamed by this pipeline.

## Source of truth

- `pon/src/sdist/mod.rs` — sdist validation and transition to the wheel
  installer.
- `pon/src/sdist/build.rs` — PEP 517 build, wheel validation/cache, and the
  exact Flit fixture bridge gate.
- `pon/src/cli.rs` — package-manager command integration and its tests.