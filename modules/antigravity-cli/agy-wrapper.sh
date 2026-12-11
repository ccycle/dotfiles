#!/usr/bin/env bash
set -euo pipefail

real_agy="${AGY_REAL_BIN:-$HOME/.local/bin/agy}"
if [ ! -x "$real_agy" ]; then
  echo "Error: agy not found at $real_agy -- install it with: agy-install" >&2
  exit 127
fi

sandbox_nix_dirs=(--add-dir /nix/store --add-dir /run/current-system)

has_settings=false
for arg in "$@"; do
  case "$arg" in
  --settings | --settings=*)
    has_settings=true
    break
    ;;
  --)
    break
    ;;
  esac
done

worktrees_root="$HOME/.herdr/worktrees"
if [ "$has_settings" = false ] && [ -d "$worktrees_root" ]; then
  cwd_real="$(pwd -P)"
  root_real="$(cd "$worktrees_root" && pwd -P)"
  case "$cwd_real" in
  "$root_real"/*)
    trust_json="$(jq -nc --arg p "$cwd_real" '{trustedWorkspaces: [$p]}')"
    exec "$real_agy" "${sandbox_nix_dirs[@]}" --settings "$trust_json" "$@"
    ;;
  esac
fi

exec "$real_agy" "${sandbox_nix_dirs[@]}" "$@"
