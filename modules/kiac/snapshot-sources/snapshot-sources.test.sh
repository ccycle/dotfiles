#!/usr/bin/env bash
set -euo pipefail
script="$(cd "$(dirname "$0")" && pwd)/snapshot-sources.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
root="$tmp/app root"

fail() {
  echo "FAIL: $1" >&2
  exit 1
}
snapshot() {
  mkdir -p "$root/snapshots/$1"
  touch "$root/snapshots/$1/snapshot"
  printf '{"source":"%s","destination":"\\/"}' "$2" >"$root/snapshots/$1/snapshot-info"
}

snapshot good "$root/snapshots/good/snapshot"
snapshot stale "/nonexistent/snapshots/stale/snapshot"
mkdir -p "$root/snapshots/ingest"

stale="$root/snapshots/stale/snapshot-info"
[ "$(bash "$script" "$root")" = "$stale" ] || fail "check lists only the stale snapshot"
grep -q nonexistent "$stale" || fail "check must not write"

bash "$script" --repair "$root" >/dev/null
[ "$(jq -r .source "$stale")" = "$root/snapshots/stale/snapshot" ] || fail "repair points at the sibling"
[ "$(jq -r .destination "$stale")" = / ] || fail "repair keeps other fields"
grep -q nonexistent "$stale.pre-repair" || fail "repair keeps a backup"
[ -z "$(bash "$script" "$root")" ] || fail "nothing stale after repair"

if bash "$script" "$tmp/missing" 2>/dev/null; then fail "a missing app root must fail"; fi
echo PASS
