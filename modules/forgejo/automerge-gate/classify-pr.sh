#!/usr/bin/env bash
set -euo pipefail

human_required=(
  '"*'
  'modules/forgejo/automerge-gate/*'
  '.forgejo/*'
  '.agents/*'
  '.sops.yaml'
  'secrets*.yaml'
  '*/secrets*.yaml'
  'flake.nix'
  'flake.lock'
  'modules/herdr/config.toml'
  'modules/ghostty/*'
  'modules/zsh/*'
  'modules/stylix/*'
  'modules/tmux/*'
  'modules/fzf/*'
  'modules/tailscale/*'
  'modules/pocket-id/*'
  'modules/sops/*'
  'modules/comin/*'
  'modules/caddy/*'
  'modules/git/*'
  'modules/ssh/*'
  'modules/system/*'
  'modules/claude/*'
  'modules/agents/*'
  'modules/monitoring/alertmanager.yml'
  'modules/monitoring/ntfy/*'
  'modules/monitoring/ca/*'
)

auto_merge_eligible=(
  'modules/monitoring/prometheus-rules.yml'
  'modules/monitoring/prometheus.yml'
  'modules/monitoring/alloy-config.alloy'
  'modules/monitoring/scrape/*'
  'modules/monitoring/grafana/dashboards/*'
  'modules/monitoring/tests/*'
  '*/tests/*'
  '*.test.sh'
  '*-bench.*'
)

matching_rule() {
  local path=$1 rule
  shift
  for rule in "$@"; do
    # shellcheck disable=SC2254
    case $path in
    $rule)
      echo "$rule"
      return 0
      ;;
    esac
  done
  return 1
}

lane=A
paths=()
while IFS= read -r path; do
  [ -n "$path" ] || continue
  paths+=("$path")
  if rule=$(matching_rule "$path" "${human_required[@]}"); then
    echo "B	$path	human-required: $rule" >&2
    lane=B
  elif rule=$(matching_rule "$path" "${auto_merge_eligible[@]}"); then
    echo "A	$path	auto-merge-eligible: $rule" >&2
  else
    echo "B	$path	not on the auto-merge allowlist" >&2
    lane=B
  fi
done

if [ "${#paths[@]}" -eq 0 ]; then
  echo "B	(no changed paths)	nothing to merge" >&2
  lane=B
fi

if [ "$lane" = A ] && [ -n "${AUTOMERGE_LLM_HOOK:-}" ]; then
  verdict=$(printf '%s\n' "${paths[@]}" | "$AUTOMERGE_LLM_HOOK") || verdict=hook-failed
  if [ "$verdict" != A ]; then
    echo "B	(all paths)	LLM hook escalated: $verdict" >&2
    lane=B
  fi
fi

echo "$lane"
