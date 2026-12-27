#!/usr/bin/env bash
set -euo pipefail
shopt -s nullglob

usage="usage: snapshot-sources.sh [--repair] <apple-container-app-root>"
repair=0
if [ "${1:-}" = "--repair" ]; then
  repair=1
  shift
fi
snapshots="${1:?$usage}/snapshots"
test -d "$snapshots" || {
  echo "snapshot-sources: no directory $snapshots" >&2
  exit 1
}

for info in "$snapshots"/*/snapshot-info; do
  source=$(jq -er .source "$info")
  [ -e "$source" ] && continue
  echo "$info"
  [ "$repair" = 1 ] || continue
  sibling="${info%/snapshot-info}/snapshot"
  test -f "$sibling" || {
    echo "snapshot-sources: nothing to point at, missing $sibling" >&2
    exit 1
  }
  cp -p "$info" "$info.pre-repair"
  jq -c --arg source "$sibling" '.source = $source' "$info.pre-repair" >"$info"
done
