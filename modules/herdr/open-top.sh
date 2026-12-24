#!/usr/bin/env bash
set -euo pipefail

. "$HOME/.config/herdr/top.env"
: "${top_dir:?top.env must set top_dir}"
: "${top_kind:?top.env must set top_kind}"
: "${top_args:?top.env must set top_args}"

id=$(herdr workspace list | jq -r 'first(.result.workspaces[] | select(.label == "top") | .workspace_id) // empty')
[ -n "$id" ] || id=$(herdr workspace create --cwd "$top_dir" --label top --no-focus | jq -er '.result.workspace.workspace_id')
herdr workspace focus "$id"

agents=$(herdr agent list)
if jq -e --arg id "$id" 'any(.result.agents[]; .workspace_id == $id)' <<<"$agents" >/dev/null; then
  pane=$(herdr tab create --workspace "$id" --cwd "$top_dir" --focus | jq -er '.result.root_pane.pane_id')
else
  pane=$(herdr pane list --workspace "$id" | jq -er '.result.panes[0].pane_id')
fi
name=$(jq -r '[.result.agents[].name] as $used
  | first(("top", "top-\(range(2; infinite))") | select(. as $n | $used | index($n) | not))' <<<"$agents")
herdr agent start "$name" --kind "$top_kind" --pane "$pane" -- "${top_args[@]}"
