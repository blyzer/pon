# Native OS and POSIX implementation map

Status: current source-oriented implementation map. This document describes
the implementation seams and qualification work; it does not add a new
platform-support guarantee. The normative current behavior is in the
[native OS/POSIX contract](../contracts/native-os-posix.md).

## Runtime flow

```mermaid
flowchart LR
    PY[Python code] --> OSPY[Vendored os.py]
    OSPY --> OSSEED[Native os seed]
    OSPY --> POSIX[Native posix seed]
    OSSEED --> LIBC[Host libc / POSIX calls]
    POSIX --> LIBC
    LIBC --> HOST[Host filesystem and process state]
    OSSEED --> CAPS[os.supports_* sets]
    POSIX --> HAVE[posix._have_functions]
    SYSCONF[Pon sysconfigdata] --> HAVEVARS[HAVE_* build variables]
```

The native seeds share a curated set of functions, while `os.py` provides
Python-level behavior and exports. `posix._have_functions`, `os.supports_*`,
and Pon's sysconfig `HAVE_*` variables are separate metadata consumers of the
same capability area; source changes must keep them consistent. They are
currently hand-maintained rather than generated from one target-aware
capability table.

## Implementation seams

| Concern | Source seam | Behavior to preserve |
| --- | --- | --- |
| Native module exports and capability sets | `pon-runtime/src/native/os.rs::build_attrs` | `os`/`posix` export boundaries and exact `supports_*` memberships. |
| `posix` installation and cross-module registration | `pon-runtime/src/native/posix.rs` | Register only function objects present on the installed `posix` surface. |
| Syscall and argument handling | `pon-runtime/src/native/os.rs` | Validate path/fd/keyword combinations; translate errno; reject unsupported combinations explicitly. |
| `stat_result` object and sequence behavior | `pon-runtime/src/native/os.rs` | Keep named fields, ten-item sequence order, indexing bounds, and `stat`/`lstat` symlink semantics aligned. |
| POSIX build metadata | `pon-runtime/src/native/sysconfigdata.rs` | Keep `HAVE_*` values consistent with symbols actually linked and advertised for the target. |
| Tagged sequence inputs | `pon-runtime/src/abi/seq.rs` | Reject non-sequence immediate values without treating tagged integers as heap pointers. |
| CPython oracle platform facts | `pon-conformance/src/full.rs` | Prime installed CPython's build configuration before loading vendored `sysconfig` sources. |

The main fd-relative routes are `stat`/`lstat`, `access`, `chmod`, `chown`,
`open`, `readlink`, `rename`/`replace`, `link`, `symlink`, `unlink`, `rmdir`,
`mkdir`, `mkfifo`, `mknod`, and `utime`. Their native calls are host operations;
calling them does not create an OMP2 isolation boundary.

## Oracle metadata and vendored tests

The full-suite runner uses the selected installed CPython executable as the
oracle while keeping CPython test and standard-library sources vendored in the
repository. On the CPython side, the generated driver temporarily removes the
vendored library path, imports the installed interpreter's `sysconfig`, and
primes `get_config_vars()` before evicting that module and restoring the
vendored path. This makes the vendored `sysconfig` implementation observe the
oracle binary's build-time `HAVE_*` values instead of accidentally inheriting
metadata for the machine that produced the vendored sources. This setup is
CPython-oracle-only; Pon continues to use its own runtime metadata.

This distinction matters for capability-guarded tests: a wrong `HAVE_*` value
can make the oracle skip or run a test for a capability that the installed
interpreter does not actually have. The exact oracle executable/build remains
part of the evidence for a differential result; the metadata fix does not
change the vendored test source or make Pon support a host operation.

The source revision and executable version remain distinct. The vendored
`REVISION` is `v3.14.0`; the shared conformance preflight now queries
`sys.version_info[:3]` from `python3.14` and rejects any version other than
`3.14.0` with an expected/actual diagnostic before a CPython-backed gate runs.
Before that guard was added, this host resolved `python3.14` to 3.14.8 and
`python3` to 3.15.0; the old 3.14.8 results are same-minor exploratory evidence,
not exact evidence for the vendored 3.14.0 pin. If `python3.14` is absent, the
pre-existing unsupported or built-in-golden behavior remains unchanged.

The remaining environment action is to provision CPython 3.14.0 as
`python3.14` in CI and in environments used to update floors. If patch-level
flexibility is later intentional, first change the runner/report schema to
record both the vendored source revision and actual runtime version, and define
how floors are keyed. Do not relabel a patch-release result by changing only
the floor tag. Keep the sysconfig priming step: it solves build-capability
metadata selection, not version drift.

## Qualification sequence

1. For a new operation, add behavior and negative-case tests before advertising
   it in `os.supports_*` or `posix._have_functions`.
2. Verify that sysconfig metadata, exported operation availability, and
   target-specific `cfg` gates agree; do not treat a hard-coded `HAVE_* = 1`
   as a cross-platform probe.
3. Run focused runtime tests and the `test_posix` differential suite on every
   supported target. Include descriptor arguments, `dir_fd`, symlink flags,
   errno mapping, and platform-specific unsupported cases where applicable.
4. For shared runtime helpers, run the focused tagged-value tests as well as
   the OS suite. Keep JIT/AoT gates proportional to the affected execution
   paths; OS syscall-only changes do not by themselves change generated code.
5. Do not call `os.popen` complete until pipe streaming, write modes, and child
   exit/status semantics have explicit implementation and tests.

An ADR is not added for each native operation. If Pon later adopts a durable
cross-platform policy for which host APIs it guarantees, record that policy in
an ADR before changing the contract; until then this map and the current
contract describe the implementation and its qualification limits.