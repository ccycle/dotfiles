#!/usr/bin/env bash
set -euo pipefail

root="/tmp/workspace-order-${SESSION_NAME:?run from the herdr-workspace-order tape}"
mkdir -p "$root"
cat >"$root/focus" <<'SH'
#!/bin/sh
herdr workspace focus "$(herdr workspace list | jq -r --arg l "$1" '.result.workspaces[] | select(.label == $l) | .workspace_id')" >/dev/null
SH
cat >"$root/show" <<'SH'
#!/bin/sh
clear
herdr workspace list | jq -r '"ORDER: " + ([.result.workspaces[].label] | join(" "))'
rm -rf "$(dirname "$0")"
SH
chmod +x "$root/focus" "$root/show"

repo="$root/app"
git init -q -b main "$repo"
git -C "$repo" -c user.name=demo -c user.email=demo@example.invalid -c commit.gpgsign=false commit -q --allow-empty -m init
herdr workspace create --cwd "$root" --label notes --no-focus >/dev/null
herdr workspace create --cwd "$repo" --label app --no-focus >/dev/null
for branch in feat-a feat-b; do
  herdr worktree create --cwd "$repo" --branch "$branch" --path "$root/$branch" --label "$branch" --no-focus --trust-repository >/dev/null
done
herdr workspace create --cwd "$root" --label infra --no-focus >/dev/null
"$root/focus" feat-b
