#!/usr/bin/env bash
set -euo pipefail

declared="${1:?usage: merge-hooks.sh <declared hooks.json> <live hooks.json>}"
live="${2:?usage: merge-hooks.sh <declared hooks.json> <live hooks.json>}"

live_json='{}'
if [ -e "$live" ]; then
  if ! live_json="$(jq -e . "$live")"; then
    echo "Error: $live is not valid JSON. Fix or delete it, then re-run darwin-rebuild." >&2
    exit 1
  fi
fi

mkdir -p "$(dirname "$live")"
merged="$(mktemp "$live.XXXXXX")"
trap 'rm -f "$merged"' EXIT
jq -n --argjson live "$live_json" --slurpfile declared "$declared" '$live + $declared[0]' >"$merged"
chmod 644 "$merged"
mv -f "$merged" "$live"
