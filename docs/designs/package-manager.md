# Package-manager implementation map

Status: current source-oriented design map. The package manager is under active
development; this document records the current path and its boundaries, not a
claim of complete PyPI compatibility.

The package manager began in separate `pon-pm`/CLI components and was
consolidated into the `pon` workspace application (`283ff9d`). The history
added index resolution, wheel and source-distribution installation, PEP 517
build hooks, and managed-environment commands. These are implementation
milestones, not separate architecture decisions for every command.

## Current package flow

```mermaid
flowchart LR
    REQ[pyproject.toml and requirements] --> RES[PubGrub resolver]
    RES --> IDX[Simple index, direct URL, or VCS source]
    RES --> LOCK[pon.lock]
    IDX --> ART[Download and hash validation]
    LOCK --> ART
    ART --> WHL[Wheel validation and installation]
    ART --> SDIST[Isolated PEP 517 sdist build]
    SDIST --> WHL
    WHL --> ENV[Managed environment]
    ENV --> RUN[pon run]
    RUN --> IR[Shared parse → IR → runtime path]
    WHL -. native extension qualification is separate .-> CAPI[Pon C-extension contract]
```

`pon` exposes project, resolution, installation, environment, and run commands.
The current README identifies PubGrub resolution and support paths for the
PyPI simple index, wheels, sdists, editable installs, and VCS requirements.
The workspace map identifies the implementation seams under `pon/src/`:
`index`, `resolve`, `install`, `wheel`, and `sdist`.

## Build and compatibility boundary

An sdist is an input artifact. Pon builds it into a wheel using its current
PEP 517 path, validates the wheel, and sends it through ordinary wheel
installation. The detailed build behavior and narrow Flit fixture exception
are normative in the [source-distribution build contract](../contracts/package-building.md).

Successful resolution, compilation, wheel-tag validation, or installation
does not prove that the installed package's runtime behavior works under Pon.
This distinction is especially important for native modules: rebuilding an
extension against Pon's headers and qualifying its ABI are separate from
building a wheel. See the [C-extension contract](../contracts/capi.md).

## Implementation and verification notes

- Keep resolution, artifact acquisition, build, wheel validation, installation,
  and runtime import as separately diagnosable stages.
- Preserve the resolved artifact identity and hash checks when changing cache
  or build behavior.
- Test both wheel installation and sdist-to-wheel transitions; an sdist build
  test alone does not qualify the resulting extension.
- The current source-distribution contract documents the PEP 517 hooks and
  exact test fixture bridge. Broader backend or package compatibility must be
  established by package-level evidence, not inferred from that fixture.
- The package-manager end-to-end test is part of the `full` gate, not the
  default `fast` gate; see the [conformance contract](../contracts/conformance.md).