#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FOCUS_HISTORY_DIR="$(cd "$SUITE_DIR/../../.." && pwd)"

PYTHONPATH="$FOCUS_HISTORY_DIR" python3 -I -B -m unittest discover -s "$SUITE_DIR" -p 'test_*.py' -v
