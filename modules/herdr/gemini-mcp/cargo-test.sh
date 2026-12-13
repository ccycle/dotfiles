#!/usr/bin/env bash
set -euo pipefail

crate_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(git -C "$crate_dir" rev-parse --show-toplevel)"

if ! libiconv_out="$(nix build --no-link --print-out-paths --inputs-from "$repo_root" nixpkgs#libiconv)" ||
  [ ! -d "$libiconv_out/lib" ]; then
  echo "cargo-test.sh: could not resolve libiconv from the flake's nixpkgs (nix build --inputs-from $repo_root nixpkgs#libiconv); cargo test cannot link -liconv without it." >&2
  exit 1
fi

cd "$crate_dir"
RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-L $libiconv_out/lib" \
  GIT_CONFIG_GLOBAL=/dev/null \
  GIT_CONFIG_NOSYSTEM=1 \
  TMPDIR=/tmp \
  exec cargo test "$@"
