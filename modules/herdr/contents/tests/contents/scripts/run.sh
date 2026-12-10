#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CONTENTS_DIR="$(cd "$SUITE_DIR/../../.." && pwd)"

PYTHONPATH="$CONTENTS_DIR" python3 -I -B -m unittest discover -s "$SUITE_DIR" -p 'test_*.py' -v
