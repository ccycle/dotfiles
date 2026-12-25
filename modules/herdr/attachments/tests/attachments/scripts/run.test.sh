#!/usr/bin/env bash
set -euo pipefail

suite="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
tools=$(nix build --inputs-from "$(git -C "$suite" rev-parse --show-toplevel)" \
  nixpkgs#cargo nixpkgs#rustc nixpkgs#python3 nixpkgs#jq nixpkgs#fzf \
  --no-link --print-out-paths | grep -v -- '-man$' | sed 's|$|/bin|' | paste -sd: -)
PATH="$tools:$PATH" exec bash "$suite/run.sh"
