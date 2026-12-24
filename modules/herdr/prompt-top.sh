#!/usr/bin/env bash
set -euo pipefail
trap 'exit 0' INT

echo "Send to top: Enter sends, Ctrl-C cancels"
IFS= read -r -e -p "> " text || exit 0
[[ $text =~ [^[:space:]] ]] || exit 0

fail() {
  echo "$1"
  echo "Open top with prefix+shift+t. Press Enter to close."
  read -r _ </dev/tty || true
  exit 1
}

pane=$("$(dirname "$0")/open-top.sh" --ensure-only) || fail "could not ensure the top agent"
out=$(herdr agent prompt "$pane" "$text" 2>&1) || fail "$out"
