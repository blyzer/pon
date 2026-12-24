#!/usr/bin/env bash
# Compile the runtime's actual selector tables without a target linker or SDK.
# A dedicated target directory keeps the libc metadata glob unambiguous.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$(mktemp -d)"
trap 'rm -r -- "$CARGO_TARGET_DIR"' EXIT
test "$#" -gt 0
for target in "$@"; do
  echo "Checking selectors for $target"
  cargo check --locked -p libc --target "$target"
  metadata=("$CARGO_TARGET_DIR/$target/debug/deps/"liblibc-*.rmeta)
  test "${#metadata[@]}" -eq 1
  rustc --edition=2024 --crate-type=lib --emit=metadata --target "$target" \
    --extern "libc=${metadata[0]}" -o "$CARGO_TARGET_DIR/selectors.rmeta" - <<'RS'
#[path = "pon-runtime/src/native/os/selectors.rs"]
mod selectors;
const _: () = {
    assert!(!selectors::SYSCONF_NAMES.is_empty());
    assert!(!selectors::PATHCONF_NAMES.is_empty());
};
RS
done
