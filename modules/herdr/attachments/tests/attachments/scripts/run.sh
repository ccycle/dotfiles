#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CONTENTS_DIR="$(cd "$SUITE_DIR/../../.." && pwd)"

if [ -z "${HERDR_ATTACHMENTS_CMD:-}" ]; then
  cargo build --manifest-path "$CONTENTS_DIR/Cargo.toml" --target-dir "$CONTENTS_DIR/target" --quiet
  export HERDR_ATTACHMENTS_CMD="$CONTENTS_DIR/target/debug/herdr-attachments"
fi

python3 -I -B -m unittest discover -s "$SUITE_DIR" -p 'test_*.py' -v
