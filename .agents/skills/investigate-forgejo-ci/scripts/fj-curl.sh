#!/usr/bin/env bash
set -euo pipefail

host="${1:?usage: fj-curl.sh <forgejo-host> <curl args...>}"
shift

[ "$host" = forgejo.mac-mini-m4-pro.internal ] || {
  echo "fj-curl.sh: no agent token for $host" >&2
  exit 1
}
token="$(cat /run/secrets/agent-forgejo-token)"
[ -n "$token" ] || {
  echo "fj-curl.sh: /run/secrets/agent-forgejo-token is empty" >&2
  exit 1
}
curl -K <(printf 'header = "Authorization: token %s"\n' "$token") "$@"
