#!/usr/bin/env bash
set -euo pipefail

usage="usage: herdr-install-plugins <herdr-binary> <plugins-json> <sync-local-script> [--prune]"
herdr="${1:?$usage}"
plugins_json="${2:?$usage}"
sync_local="${3:?$usage}"
shift 3

prune=0
for arg in "$@"; do
  case "$arg" in
  --prune) prune=1 ;;
  *)
    echo "herdr-install-plugins: unknown argument: $arg ($usage)" >&2
    exit 2
    ;;
  esac
done

missing=()
for tool in git curl jq; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if [ ! -x "$herdr" ] && ! command -v "$herdr" >/dev/null 2>&1; then
  missing+=("$herdr")
fi
if [ "${#missing[@]}" -gt 0 ]; then
  echo "herdr-install-plugins: missing required command(s): ${missing[*]}" >&2
  exit 1
fi

if [ ! -f "$plugins_json" ]; then
  echo "herdr-install-plugins: plugins manifest not found: $plugins_json" >&2
  exit 1
fi

if [ ! -f "$sync_local" ]; then
  echo "herdr-install-plugins: sync-local script not found: $sync_local" >&2
  exit 1
fi

installed_ids="$("$herdr" plugin list --json | jq -r '.result.plugins[].plugin_id')"

github_ids=()
while IFS=$'\t' read -r id repo ref; do
  github_ids+=("$id")
  if grep -qxF "$id" <<<"$installed_ids"; then
    echo "==> updating $id"
    "$herdr" plugin update "$id" -y
  else
    echo "==> installing $id from $repo"
    if [ -n "$ref" ]; then
      "$herdr" plugin install "$repo" --ref "$ref" -y
    else
      "$herdr" plugin install "$repo" -y
    fi
  fi
done < <(jq -r '.github[] | [.id, .repo, (.ref // "")] | @tsv' "$plugins_json")

bash "$sync_local" "$herdr" "$plugins_json"

declared_ids="$(jq -r '(.github[].id, .local[].id)' "$plugins_json")"
installed_ids="$("$herdr" plugin list --json | jq -r '.result.plugins[].plugin_id')"

for id in "${github_ids[@]+"${github_ids[@]}"}"; do
  if ! grep -qxF "$id" <<<"$installed_ids"; then
    echo "herdr-install-plugins: $id is still not listed by 'herdr plugin list' after install" >&2
    exit 1
  fi
done

undeclared=()
while IFS= read -r id; do
  [ -z "$id" ] && continue
  if ! grep -qxF "$id" <<<"$declared_ids"; then
    undeclared+=("$id")
  fi
done <<<"$installed_ids"

if [ "${#undeclared[@]}" -gt 0 ]; then
  if [ "$prune" = 1 ]; then
    for id in "${undeclared[@]}"; do
      echo "==> pruning undeclared plugin $id"
      "$herdr" plugin uninstall "$id" >/dev/null
    done
  else
    echo "herdr-install-plugins: undeclared installed plugin(s): ${undeclared[*]}"
    echo "herdr-install-plugins: re-run with --prune or run 'herdr plugin uninstall <id>' to remove"
  fi
fi

echo "herdr-install-plugins: all declared plugins reconciled"
