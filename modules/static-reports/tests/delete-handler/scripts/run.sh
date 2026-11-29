#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(git -C "$SUITE_DIR" rev-parse --show-toplevel)"

exec nix shell --inputs-from "$REPO_ROOT" nixpkgs#python3 -c python3 -I "$SUITE_DIR/test_delete_report.py" -v
