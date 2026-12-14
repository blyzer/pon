# POSIX surrogateescape support

Use `os.fsdecode` and `os.fsencode` to round-trip arbitrary POSIX filename bytes.
The runtime stores escaped bytes as U+DC80 through U+DCFF, separately from
literal U+FFFD. The Rust display view alone cannot distinguish them. Use the
canonical bytes for slicing and the object-aware codecs for text streams.

`open`, `os.open`, `stat`, `unlink`, `readlink`, `listdir`, `scandir` and
`walk` support escaped names on Unix. Directory traversal keeps native paths
until it constructs Python results.

## Current limits

The following operations still use the UTF-8-only path helper and raise
`UnicodeError` for non-UTF-8 input.

- Directory and metadata operations include `chdir`, `chroot`, `mkdir`,
  `makedirs`, `rmdir`, `lstat`, `statvfs`, `pathconf`, `access`, `utime`,
  `truncate`, `chmod`, `lchmod`, `chown`, `lchown`, `chflags` and `lchflags`.
- Other filesystem operations include `link`, `symlink`, `rename`, `replace`,
  `mkfifo` and `mknod`.
- The exec, spawn and posix_spawn families, `system`, `initgroups` and
  `getgrouplist` also use this helper for paths, commands or usernames.

Plain f-string interpolation, `format(value)`, `"{}".format(value)` and
`"%s" % value` preserve escaped bytes. More complex formats and translation
tables have limited support. Unsupported direct operations raise `ValueError`.
For string transformations that temporarily map escapes to private-use
characters, literal U+F0000 through U+F007F mixed with escapes also raise
`ValueError` to prevent ambiguity. Non-builtin codecs such as UTF-16 reject
surrogate-bearing strings instead of encoding separate segments.
