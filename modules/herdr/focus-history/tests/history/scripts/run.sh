#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FOCUS_HISTORY_DIR="$(cd "$SUITE_DIR/../../.." && pwd)"

cargo test --release --quiet --manifest-path "$FOCUS_HISTORY_DIR/Cargo.toml"
cargo build --release --quiet --manifest-path "$FOCUS_HISTORY_DIR/Cargo.toml"
FOCUS_HISTORY_BIN="$FOCUS_HISTORY_DIR/target/release/herdr-focus-history" \
  python3 -I -B -m unittest discover -s "$SUITE_DIR" -p 'test_*.py' -v
