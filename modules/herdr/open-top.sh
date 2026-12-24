#!/usr/bin/env bash
set -euo pipefail

case "$#:${1-}" in
0:) ensure_only= ;;
1:--ensure-only) ensure_only=1 ;;
*)
  echo "usage: open-top.sh [--ensure-only]" >&2
  exit 2
  ;;
esac

. "$HOME/.config/herdr/top.env"
: "${top_dir:?top.env must set top_dir}"
: "${top_kind:?top.env must set top_kind}"
: "${top_args:?top.env must set top_args}"

id=$(herdr workspace list | jq -r 'first(.result.workspaces[] | select(.label == "top") | .workspace_id) // empty')
[ -n "$id" ] || id=$(herdr workspace create --cwd "$top_dir" --label top --no-focus | jq -er '.result.workspace.workspace_id')
[ -n "$ensure_only" ] || herdr workspace focus "$id"

agents=$(herdr agent list)
running=$(jq -r --arg id "$id" '[.result.agents[] | select(.workspace_id == $id)]
  | sort_by(.name != "top") | first | .pane_id // empty' <<<"$agents")
if [ -n "$running" ] && [ -n "$ensure_only" ]; then
  echo "$running"
  exit
elif [ -n "$running" ]; then
  pane=$(herdr tab create --workspace "$id" --cwd "$top_dir" --focus | jq -er '.result.root_pane.pane_id')
else
  pane=$(herdr pane list --workspace "$id" | jq -er '.result.panes[0].pane_id')
fi
name=$(jq -r '[.result.agents[].name] as $used
  | first(("top", "top-\(range(2; infinite))") | select(. as $n | $used | index($n) | not))' <<<"$agents")
start() { herdr agent start "$name" --kind "$top_kind" --pane "$pane" -- "${top_args[@]}"; }
if [ -n "$ensure_only" ]; then
  start >&2
  echo "$pane"
else
  start
fi
