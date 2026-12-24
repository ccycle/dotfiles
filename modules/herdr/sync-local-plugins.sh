#!/usr/bin/env bash
set -euo pipefail

usage="usage: sync-local-plugins.sh <herdr-binary> <plugins-json>"
herdr="${1:?$usage}"
plugins_json="${2:?$usage}"
tag="[herdr-local-plugins-sync]"

if ! command -v jq >/dev/null 2>&1; then
  echo "$tag missing required command: jq" >&2
  exit 1
fi

if [ ! -f "$plugins_json" ]; then
  echo "$tag plugins manifest not found: $plugins_json" >&2
  exit 1
fi

declared_ids=()
while IFS=$'\t' read -r id rel_dir; do
  declared_ids+=("$id")
  plugin_dir="$HOME/$rel_dir"
  if [ ! -f "$plugin_dir/herdr-plugin.toml" ]; then
    echo "$tag $plugin_dir/herdr-plugin.toml is missing; apply the dotfiles (darwin-rebuild) first" >&2
    exit 1
  fi
  echo "$tag linking $id from $plugin_dir"
  "$herdr" plugin link "$plugin_dir" >/dev/null
done < <(jq -r '.local[] | [.id, .dir] | @tsv' "$plugins_json")

is_declared_local() {
  local needle="$1"
  local existing
  for existing in "${declared_ids[@]+"${declared_ids[@]}"}"; do
    if [ "$existing" = "$needle" ]; then
      return 0
    fi
  done
  return 1
}

plugins_list="$("$herdr" plugin list --json)"

while IFS=$'\t' read -r id manifest_path; do
  if is_declared_local "$id"; then
    continue
  fi
  if [ ! -f "$manifest_path" ]; then
    echo "$tag pruning stale local plugin $id (missing manifest: $manifest_path)"
    "$herdr" plugin uninstall "$id" >/dev/null
  else
    echo "$tag Warning: undeclared local plugin $id is still linked ($manifest_path)"
  fi
done < <(jq -r '.result.plugins[] | select(.source.kind == "local") | [.plugin_id, (.manifest_path // "")] | @tsv' <<<"$plugins_list")

installed_ids="$(jq -r '.result.plugins[].plugin_id' <<<"$("$herdr" plugin list --json)")"
for id in "${declared_ids[@]+"${declared_ids[@]}"}"; do
  if ! grep -qxF "$id" <<<"$installed_ids"; then
    echo "$tag $id is still not listed by 'herdr plugin list' after link" >&2
    exit 1
  fi
done
