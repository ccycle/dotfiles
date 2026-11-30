#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
failures=0

expect() {
  local name="$1" want="$2" runners="$3" verdict="$4" got
  got=$(jq -r --argjson want "$want" -f "$here/runner-labels.jq" <<<"$runners" | cut -f1)
  if [ "$got" = "$verdict" ]; then echo "ok   $name"; else
    echo "FAIL $name: expected $verdict, got $got"
    failures=$((failures + 1))
  fi
}

expect "declared labels match" '["macos-latest"]' '[{"name":"r","labels":["macos-latest","native"]}]' pass
expect "raw register labels with :host do not match" '["macos-latest"]' '[{"name":"r","labels":["macos-latest:host","native:host"]}]' fail
expect "no runners" '["macos-latest"]' '[]' fail
expect "labels split across runners do not match" '["a","b"]' '[{"name":"r1","labels":["a"]},{"name":"r2","labels":["b"]}]' fail
expect "one of several runners matches" '["a","b"]' '[{"name":"r1","labels":["a"]},{"name":"r2","labels":["a","b"]}]' pass

exit "$failures"
