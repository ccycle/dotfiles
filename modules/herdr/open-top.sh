#!/usr/bin/env bash
set -euo pipefail

. "$HOME/.config/herdr/top.env"
: "${top_dir:?top.env must set top_dir}"
: "${top_kind:?top.env must set top_kind}"
: "${top_args:?top.env must set top_args}"

id=$(herdr workspace list | jq -r 'first(.result.workspaces[] | select(.label == "top") | .workspace_id) // empty')
[ -n "$id" ] || id=$(herdr workspace create --cwd "$top_dir" --label top --no-focus | jq -er '.result.workspace.workspace_id')
herdr workspace focus "$id"

if ! herdr agent list | jq -e --arg id "$id" 'any(.result.agents[]; .workspace_id == $id)' >/dev/null; then
  pane=$(herdr pane list --workspace "$id" | jq -er '.result.panes[0].pane_id')
  herdr agent start top --kind "$top_kind" --pane "$pane" -- "${top_args[@]}"
fi
