#!/usr/bin/env bash
set -euo pipefail

if [ "${1:-}" = "--activation" ]; then
  bash "$0" --missing-only || echo "[herdr-plugins-install] Warning: failed. Run 'herdr-install-plugins' manually." >&2
  exit 0
fi

missing_only=0
if [ "${1:-}" = "--missing-only" ]; then
  missing_only=1
fi

plugins=(
  "persiyanov.reviewr persiyanov/herdr-reviewr"
  "herdr-file-viewer smarzban/herdr-file-viewer"
  "herdr-omni mmjang/herdr-omni"
  "herdr.auto-title kryptamine/herdr-auto-title stable"
  "worktreeinclude untalfranfernandez/herdr-worktreeinclude"
  "herdr-dagr aemrebarut/herdr-dagr v0.3.1"
  "herdr-context Anthodev/herdr-context v0.20.0 1.97.1"
)

local_plugins=(
  "herdr-attachments $HOME/.config/herdr/attachments-plugin"
  "herdr-graphs $HOME/.config/herdr/graphs-plugin"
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
  read -r id repo ref toolchain <<<"$entry"
  if grep -qxF "$id" <<<"$installed_ids"; then
    if [ "$missing_only" = 0 ]; then
      echo "==> updating $id"
      env ${toolchain:+RUSTUP_TOOLCHAIN="$toolchain"} herdr plugin update "$id" -y
    fi
  else
    echo "==> installing $id from $repo"
    env ${toolchain:+RUSTUP_TOOLCHAIN="$toolchain"} herdr plugin install "$repo" ${ref:+--ref "$ref"} -y
  fi
done

for entry in "${local_plugins[@]}"; do
  read -r id dir <<<"$entry"
  if [ "$missing_only" = 1 ] && grep -qxF "$id" <<<"$installed_ids"; then
    continue
  fi
  if [ ! -f "$dir/herdr-plugin.toml" ]; then
    echo "herdr-install-plugins: $dir/herdr-plugin.toml is missing; apply the dotfiles (darwin-rebuild) first" >&2
    exit 1
  fi
  echo "==> linking $id from $dir"
  herdr plugin link "$dir" >/dev/null
done

declared_local_ids=$(printf '%s\n' "${local_plugins[@]}" | awk '{print $1}')
while IFS=$'\t' read -r id manifest; do
  if ! grep -qxF "$id" <<<"$declared_local_ids" && [ ! -f "$manifest" ]; then
    echo "==> removing stale local plugin $id"
    herdr plugin uninstall "$id" >/dev/null
  fi
done < <(herdr plugin list --json | jq -r '.result.plugins[] | select(.source.kind == "local") | [.plugin_id, (.manifest_path // "")] | @tsv')

installed_ids=$(herdr plugin list --json | jq -r '.result.plugins[].plugin_id')
for entry in "${plugins[@]}" "${local_plugins[@]}"; do
  read -r id _ <<<"$entry"
  if ! grep -qxF "$id" <<<"$installed_ids"; then
    echo "herdr-install-plugins: $id is still not listed by 'herdr plugin list' after install" >&2
    exit 1
  fi
done
dagr_root=$(herdr plugin list --json | jq -er '.result.plugins[] | select(.plugin_id == "herdr-dagr") | .plugin_root')
mkdir -p "$HOME/.local/share"
ln -sfn "$dagr_root" "$HOME/.local/share/herdr-dagr"

echo "herdr-install-plugins: all plugins installed"
