#!/usr/bin/env bash
set -euo pipefail

plugin="${1:?usage: isolated-home.sh <herdr-plugin-id>  (prints exports for eval)}"
plugins_json="${XDG_CONFIG_HOME:-$HOME/.config}/herdr/plugins.json"
home="$(mktemp -d /tmp/hh.XXXXXX)"
mkdir -p "$home/.config/herdr"
jq --arg id "$plugin" '[.[] | select(.plugin_id == $id)] | if length == 1 then . else error("plugin \($id) is not installed") end' \
  "$plugins_json" >"$home/.config/herdr/plugins.json"
git init -q -b demo "$home/repo"
printf 'export HOME=%q XDG_CONFIG_HOME=%q XDG_DATA_HOME=%q XDG_STATE_HOME=%q XDG_CACHE_HOME=%q && cd %q\n' "$home" "$home/.config" "$home/.local/share" "$home/.local/state" "$home/.cache" "$home/repo"
