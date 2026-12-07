#!/usr/bin/env bash
set -euo pipefail

declared="${1:?usage: merge-settings.sh <declared.json> <live settings.json>}"
live="${2:?usage: merge-settings.sh <declared.json> <live settings.json>}"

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
jq -n --argjson live "$live_json" --slurpfile declared "$declared" '
  $declared[0] as $d
  | $live * $d
  | .trustedWorkspaces = ((($live.trustedWorkspaces // []) + ($d.trustedWorkspaces // [])) | unique)
' >"$merged"
chmod 600 "$merged"
mv -f "$merged" "$live"
