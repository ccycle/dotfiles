#!/usr/bin/env bash
set -euo pipefail

crate="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
if [ -n "${CLAUDE_HOOKS_BIN_DIR:-}" ]; then
  echo "$CLAUDE_HOOKS_BIN_DIR"
  exit 0
fi
if ! command -v cargo >/dev/null; then
  PATH="$(nix build --inputs-from "$(git -C "$crate" rev-parse --show-toplevel)" nixpkgs#cargo nixpkgs#rustc \
    --no-link --print-out-paths | grep -v -- '-man$' | sed 's|$|/bin|' | paste -sd: -):$PATH"
fi
cargo build --release --quiet --manifest-path "$crate/Cargo.toml" >&2
echo "$crate/target/release"
