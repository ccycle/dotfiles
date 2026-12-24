#!/usr/bin/env bash
set -euo pipefail

plugins=(
  "persiyanov.reviewr persiyanov/herdr-reviewr"
  "herdr-file-viewer smarzban/herdr-file-viewer"
  "herdr-omni mmjang/herdr-omni"
  "herdr.auto-title kryptamine/herdr-auto-title stable"
)

missing=()
for tool in herdr git curl jq; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if [ "${#missing[@]}" -gt 0 ]; then
  echo "herdr-install-plugins: missing required command(s): ${missing[*]}" >&2
  exit 1
fi

installed_ids=$(herdr plugin list --json | jq -r '.result.plugins[].plugin_id')

for entry in "${plugins[@]}"; do
  read -r id repo ref <<<"$entry"
  if grep -qxF "$id" <<<"$installed_ids"; then
    echo "==> updating $id"
    herdr plugin update "$id" -y
  else
    echo "==> installing $id from $repo"
    herdr plugin install "$repo" ${ref:+--ref "$ref"} -y
  fi
done

local_plugins=(
  "ccycle.links $HOME/.config/herdr/link-plugin"
  "herdr-attachments $HOME/.config/herdr/attachments-plugin"
)

for entry in "${local_plugins[@]}"; do
  read -r id dir <<<"$entry"
  if [ ! -f "$dir/herdr-plugin.toml" ]; then
    echo "herdr-install-plugins: $dir/herdr-plugin.toml is missing; apply the dotfiles (darwin-rebuild) first" >&2
    exit 1
  fi
  echo "==> linking $id from $dir"
  herdr plugin link "$dir" >/dev/null
done

installed_ids=$(herdr plugin list --json | jq -r '.result.plugins[].plugin_id')
for entry in "${plugins[@]}" "${local_plugins[@]}"; do
  read -r id _ <<<"$entry"
  if ! grep -qxF "$id" <<<"$installed_ids"; then
    echo "herdr-install-plugins: $id is still not listed by 'herdr plugin list' after install" >&2
    exit 1
  fi
done
echo "herdr-install-plugins: all plugins installed"
