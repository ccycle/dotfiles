#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROMTOOL="$(nix build --inputs-from "$(git -C "$SUITE_DIR" rev-parse --show-toplevel)" \
  'nixpkgs#prometheus.cli' --no-link --print-out-paths)/bin/promtool"

cd "$SUITE_DIR"
"$PROMTOOL" test rules ./*.test.yml
