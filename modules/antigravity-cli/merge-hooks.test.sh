#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
declared="$here/hooks.json"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
herdr="$(nix build --inputs-from "$here" herdr#default --no-link --print-out-paths 2>/dev/null)/bin/herdr"
[ -x "$herdr" ] || {
  echo "FAIL could not build the flake-pinned herdr; the coexistence checks need the real binary" >&2
  exit 1
}

failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

merge() { bash "$here/merge-hooks.sh" "$declared" "$1/hooks.json"; }
herdr_install() { HOME="$tmp/home" ANTIGRAVITY_CLI_CONFIG_DIR="$1" "$herdr" integration install antigravity-cli >/dev/null; }
guard_is_declared() { jq -e --slurpfile d "$declared" '."dotfiles-guards" == $d[0]."dotfiles-guards"' "$1/hooks.json" >/dev/null; }
herdr_hook_present() { jq -e '.herdr.PreInvocation[0].command | contains("herdr-agent-state.sh")' "$1/hooks.json" >/dev/null; }
fresh() {
  mkdir -p "$tmp/$1"
  echo "$tmp/$1"
}

hook_command_points_at_tracked_adapter() {
  local script
  script=$(jq -r '."dotfiles-guards".PreToolUse[0].hooks[0].command' "$declared" | sed -n 's|.*\$HOME/\.claude/hooks/\([^"]*\)".*|\1|p')
  [ -n "$script" ] && [ -f "$here/../claude/hooks/$script" ]
}
check "declared hook command runs a script tracked in modules/claude/hooks" hook_command_points_at_tracked_adapter

missing_file_created() {
  local d
  d=$(fresh missing)/nested
  merge "$d" && guard_is_declared "$d" && [ "$(jq -r 'keys | join(",")' "$d/hooks.json")" = dotfiles-guards ]
}
check "missing hooks.json -> created with only the guard key" missing_file_created

merge_then_herdr() {
  local d
  d=$(fresh merge-then-herdr)
  merge "$d" && herdr_install "$d" && guard_is_declared "$d" && herdr_hook_present "$d"
}
check "merge, then real herdr install -> both keys kept" merge_then_herdr

herdr_then_merge() {
  local d before
  d=$(fresh herdr-then-merge)
  herdr_install "$d" && before=$(jq -c .herdr "$d/hooks.json") &&
    merge "$d" && guard_is_declared "$d" && [ "$(jq -c .herdr "$d/hooks.json")" = "$before" ]
}
check "real herdr install, then merge -> herdr key unchanged" herdr_then_merge

stale_guard_replaced() {
  local d
  d=$(fresh stale)
  printf '{"dotfiles-guards":{"enabled":false,"Stop":[]},"mine":{"PreInvocation":[]}}' >"$d/hooks.json"
  merge "$d" && guard_is_declared "$d" && jq -e '.mine == {"PreInvocation":[]}' "$d/hooks.json" >/dev/null
}
check "stale guard key replaced whole, unrelated keys kept" stale_guard_replaced

idempotent() {
  local d first
  d=$(fresh idempotent)
  herdr_install "$d" && merge "$d" && first=$(cat "$d/hooks.json") && merge "$d" && [ "$(cat "$d/hooks.json")" = "$first" ]
}
check "second merge changes nothing" idempotent

invalid_json_refused() {
  local d
  d=$(fresh invalid)
  printf 'not json' >"$d/hooks.json"
  ! merge "$d" 2>/dev/null && [ "$(cat "$d/hooks.json")" = "not json" ]
}
check "invalid live JSON -> fails and leaves the file alone" invalid_json_refused

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
