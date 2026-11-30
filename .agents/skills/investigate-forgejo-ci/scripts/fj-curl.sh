#!/usr/bin/env bash
set -euo pipefail

host="${1:?usage: fj-curl.sh <forgejo-host> <curl args...>}"
shift
keys="$HOME/Library/Application Support/Cyborus.forgejo-cli/keys.json"

token="$(jq -r --arg h "$host" '.hosts[$h].token // empty' "$keys" 2>/dev/null || true)"
if [ -z "$token" ]; then
  echo "fj-curl.sh: no fj token for $host in $keys; run fj auth login" >&2
  exit 1
fi
printf 'header = "Authorization: token %s"\n' "$token" | curl -K - "$@"
