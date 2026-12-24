# Native OS and POSIX contract

Status: current source contract. This records the behavior implemented by the
native `os`/`posix` seed; it is not a claim of complete CPython `os` parity or
uniform behavior across all operating systems. The Rust implementation and
vendored `os.py` are authoritative.

## Module and capability surfaces

`pon-runtime/src/native/os.rs` builds Pon's curated native attributes for both
`os` and `posix`; `pon-runtime/src/native/posix.rs` installs the latter and
registers its capability functions into the `os` module. The vendored `os.py`
continues to provide the Python-level layer. The two native modules share many
operations, but `os` also owns Python-level helpers and capability sets.

The current `os` capability sets are:

| Set | Current members |
| --- | --- |
| `supports_dir_fd` | `access`, `chmod`, `chown`, `link`, `mkdir`, `mkfifo`, `mknod`, `open`, `readlink`, `rename`, `rmdir`, `stat`, `symlink`, `unlink`, `utime`, `lstat` |
| `supports_fd` | `chmod`, `chown`, `listdir`, `stat`, `utime` |
| `supports_follow_symlinks` | `access`, `chmod`, `chown`, `link`, `stat`, `utime` |
| `supports_effective_ids` | Empty; `access(..., effective_ids=True)` is not implemented. |

`posix._have_functions` publishes the `HAVE_*` names associated with the
implemented `*at`/POSIX calls. Pon's `sysconfig` data also publishes corresponding
`HAVE_*` values. These are currently curated source declarations, not runtime
probes. Keep the lists synchronized, and do not infer that every combination
of arguments is supported on every host from set membership alone. For
example, `chmod(..., follow_symlinks=False)` is target-dependent, and
`access(..., effective_ids=True)` is explicitly unsupported.

## Filesystem operations

The file APIs call the host operating system through `libc`; they are not
emulated against a virtual filesystem. Implemented descriptor-relative paths
use the relevant `*at` calls, including `fstatat`, `faccessat`, `fchmodat`,
`fchownat`, `openat`, `readlinkat`, `renameat`, `linkat`, `mkdirat`,
`mkfifoat`, `mknodat`, `unlinkat`, and `utimensat`. The public arguments and
error translation are implemented in `pon-runtime/src/native/os.rs`.

The runtime accepts file descriptors for the operations declared in
`supports_fd`; APIs that raise on failure report invalid descriptors and host
permission/path errors through Pon's Python exception path. `os.access` is the
exception: it returns false for a failed access check. Unsupported argument
combinations must fail explicitly, not silently fall back to a different
operation.

`os.stat_result` currently supports a ten-item sequence in the CPython
`stat_result` order (`st_mode` through `st_ctime`) and exposes the implemented
named fields, including nanosecond timestamps and Darwin `st_flags` where
compiled. This is a compatibility subset: the native result type must not be
assumed to expose every platform-specific field or behavior of CPython's
`os.stat_result`.

## `os.popen` boundary

Pon currently implements read modes (`r`, `rt`, and `rb`) by executing
`/bin/sh -c`, waiting for the child to finish, capturing stdout, and returning
a wrapper around an in-memory `io.StringIO` or `io.BytesIO`. The wrapper's
`close()` returns `None` on success and otherwise the exit status in `os.wait`
form, as CPython does. Only stdout is captured; stdin and stderr are
inherited. This is not a live pipe: output is buffered until process
completion, and text that is not valid UTF-8 raises from `popen` itself, not
from a later read. Write modes are rejected with `NotImplementedError`;
unbuffered mode is rejected. Do not describe this as full CPython `os.popen`
compatibility.

## Host and safety boundary

These APIs perform operations with the Pon process's host privileges and
filesystem view. They are not a sandbox or an isolation boundary. Host kernel,
filesystem, permission, and target-OS differences remain observable and must
be covered on each supported target. OMP2 or another caller must provide its
own process/VM/Wasm isolation when running untrusted code.

## Evidence and change rules

Relevant source seams are `pon-runtime/src/native/os.rs`,
`pon-runtime/src/native/posix.rs`, `pon-runtime/src/native/sysconfigdata.rs`,
and the vendored `pon-conformance/vendor/cpython-3.14/Lib/os.py`. The
`cpython-full` driver and outcome rules are specified by the
[conformance contract](conformance.md).

For filesystem behavior changes, add or retain focused runtime cases and run
the relevant CPython `test_posix` differential suite on each claimed target.
Capability metadata must be checked alongside the operation itself, including
negative cases for unsupported flags and invalid descriptors. Never advance a
conformance floor or claim broad standard-library/platform support based only
on the presence of a native symbol or a single host run.