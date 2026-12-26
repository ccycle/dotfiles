#!/usr/bin/env bash
set -euo pipefail

rbw="$1" jq="$2" pinentry="$3" lock_timeout="$4"
config="$HOME/Library/Application Support/rbw/config.json"

# `rbw config set` stops the agent, which locks the vault:
# https://github.com/doy/rbw/blob/1.15.0/src/bin/rbw/commands.rs#L1274-L1281
[ -f "$config" ] || "$rbw" config set pinentry "$pinentry"

filter='.pinentry == $pinentry and .lock_timeout == $lock_timeout'
args=(--arg pinentry "$pinentry" --argjson lock_timeout "$lock_timeout")
current="$("$jq" "${args[@]}" "$filter" "$config")"
if [ "$current" = true ]; then
  echo "[rbw-config] already up to date, skipping"
  exit 0
fi

tmp="$(mktemp "$config.XXXXXX")"
trap 'rm -f "$tmp"' EXIT
"$jq" "${args[@]}" '.pinentry = $pinentry | .lock_timeout = $lock_timeout' "$config" >"$tmp"
mv "$tmp" "$config"
echo "[rbw-config] set pinentry to $pinentry and lock_timeout to $lock_timeout"
