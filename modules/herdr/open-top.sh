#!/usr/bin/env bash
set -euo pipefail

case "$#:${1-}" in
0:) background= focus=--focus ;;
1:--background) background=1 focus=--no-focus ;;
*)
  echo "usage: open-top.sh [--background]" >&2
  exit 2
  ;;
esac

herdr=${HERDR_BIN_PATH:?run from a herdr keybinding, which sets HERDR_BIN_PATH; PATH is not used because the keybinding shell inherits whatever environment the herdr server started in}
. "$HOME/.config/herdr/top.env"
: "${top_dir:?top.env must set top_dir}"
: "${top_kind:?top.env must set top_kind}"
: "${top_args:?top.env must set top_args}"

id=$("$herdr" workspace list | jq -r 'first(.result.workspaces[] | select(.label == "top") | .workspace_id) // empty')
[ -n "$id" ] || id=$("$herdr" workspace create --cwd "$top_dir" --label top --no-focus | jq -er '.result.workspace.workspace_id')
[ -n "$background" ] || "$herdr" workspace focus "$id"

agents=$("$herdr" agent list)
if jq -e --arg id "$id" 'any(.result.agents[]; .workspace_id == $id)' <<<"$agents" >/dev/null; then
  pane=$("$herdr" tab create --workspace "$id" --cwd "$top_dir" "$focus" | jq -er '.result.root_pane.pane_id')
else
  pane=$("$herdr" pane list --workspace "$id" | jq -er '.result.panes[0].pane_id')
fi
name=$(jq -r '[.result.agents[].name] as $used
  | first(("top", "top-\(range(2; infinite))") | select(. as $n | $used | index($n) | not))' <<<"$agents")
start() { "$herdr" agent start "$name" --kind "$top_kind" --pane "$pane" -- "${top_args[@]}"; }
if [ -n "$background" ]; then
  start >&2
  echo "$pane"
else
  start
fi
