#!/usr/bin/env bash
set -euo pipefail

config="${1:?usage: check-herdr-config.sh <config.toml>}"
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"

xdg_config_home="$(mktemp -d)"
trap 'rm -rf "${xdg_config_home}"' EXIT
mkdir "${xdg_config_home}/herdr"
cp "${config}" "${xdg_config_home}/herdr/config.toml"

if ! diagnostics="$(XDG_CONFIG_HOME="${xdg_config_home}" nix shell --inputs-from "${repo_root}" herdr -c herdr config check 2>&1)"; then
  echo "${diagnostics}"
  echo "❌ herdr rejected ${config}. Fix the key or value named above; the live ~/.config/herdr/config.toml symlinks into the main checkout, so only this check validates the worktree copy." >&2
  exit 1
fi

nix shell --inputs-from "${repo_root}" nixpkgs#python3 -c python3 -I "${repo_root}/.agents/skills/verify-change/scripts/herdr-config-invariants.py" "${config}"
