#!/usr/bin/env bash
set -euo pipefail

host="${1:?usage: fj-curl.sh <forgejo-host> <curl args...>}"
shift

if ! token="$(rbw get "$host")" || [ -z "$token" ]; then
  echo "fj-curl.sh: no token for $host from rbw; run rbw unlock, or rbw add $host" >&2
  exit 1
fi
printf 'header = "Authorization: token %s"\n' "$token" | curl -K - "$@"
