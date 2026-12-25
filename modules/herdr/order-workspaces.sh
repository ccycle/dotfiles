#!/usr/bin/env bash
set -euo pipefail

usage="usage: order-workspaces.sh <group|pin|up|down>"
command=${1:?$usage}
case "$command" in group | pin | up | down) ;; *)
  echo "$usage" >&2
  exit 2
  ;;
esac

socket=${HERDR_SOCKET_PATH:?run from a herdr keybinding, which sets HERDR_SOCKET_PATH}
focused=${HERDR_ACTIVE_WORKSPACE_ID:?run from a herdr keybinding, which sets HERDR_ACTIVE_WORKSPACE_ID}
herdr=${HERDR_BIN_PATH:?run from a herdr keybinding, which sets HERDR_BIN_PATH; PATH is not used because the keybinding shell inherits whatever environment the herdr server started in}
pins_file="${socket%.sock}.pins"
touch "$pins_file"

call() {
  printf '%s\n' "$1" | nc -U -w 2 "$socket"
}

workspaces=$(call '{"id":"list","method":"workspace.list","params":{}}' | jq -c '.result.workspaces')

pins=$(jq -R -s -c --argjson ws "$workspaces" '
  ($ws | map(.workspace_id)) as $open
  | split("\n") | map(select(. != "" and IN($open[]))) | unique' "$pins_file")
if [ "$command" = pin ]; then
  if jq -e --arg f "$focused" 'index([$f])' <<<"$pins" >/dev/null; then
    pins=$(jq -c --arg f "$focused" '. - [$f]' <<<"$pins")
  else
    pins=$(jq -c --arg f "$focused" '. + [$f]' <<<"$pins")
  fi
fi
jq -r '.[]' <<<"$pins" >"$pins_file"

plan=$(jq -c --arg cmd "$command" --arg f "$focused" --argjson pins "$pins" '
  def prefix: .label | split("[-/ ]"; null)[0];
  def grouped: . as $items
    | ($items | map(prefix) | reduce .[] as $p ([]; if index([$p]) then . else . + [$p] end))
    | [.[] as $g | $items[] | select(prefix == $g)];
  def pinned: .workspace_id | IN($pins[]);
  def settle: sort_by(.pinned | not);
  def step($i; $d): ($i + $d) as $j
    | if $j < 0 or $j >= length or .[$i].pinned != .[$j].pinned then .
      else .[$i] as $a | .[$i] = .[$j] | .[$j] = $a end;
  def move($d): (map(.ids | index([$f]) != null) | index(true)) as $i
    | if $i == null then . else step($i; $d) end;
  def apply_move: if $cmd == "up" then move(-1) elif $cmd == "down" then move(1) else . end;
  def space: if .worktree.repo_key then "repo:" + .worktree.repo_key else "ws:" + .workspace_id end;
  . as $all
  | reduce ($all[] | space) as $k ([]; if index([$k]) then . else . + [$k] end)
  | map(. as $k | [$all[] | select(space == $k)]
      | ([.[] | select(.worktree.is_linked_worktree != true)]) as $heads
      | ([.[] | select(.worktree.is_linked_worktree == true)]
         | if $cmd == "group" then grouped else . end
         | map({ids: [.workspace_id], pinned: pinned}) | settle | apply_move) as $children
      | {label: (($heads + .)[0].label), ids: ($heads | map(.workspace_id)), children: $children,
         pinned: (($heads | any(pinned)) or ($children | any(.pinned)))})
  | if $cmd == "group" then grouped else . end
  | settle | apply_move
  | [.[] | .ids[], .children[].ids[]] as $order
  | (map(select(.pinned)) | last | if . then [.ids[], .children[].ids[]] | last else null end) as $divider
  | {order: $order, divider: $divider,
     clear_pin: [$all[] | select(.tokens.pinned and (pinned | not)) | .workspace_id],
     clear_divider: [$all[] | select(.tokens.pin_divider and .workspace_id != $divider) | .workspace_id]}' <<<"$workspaces")

response=$(call "$(jq -c '{id: "move", method: "workspace.move_block", params: {workspace_ids: .order, before_workspace_id: null}}' <<<"$plan")")
if jq -e '.error' <<<"$response" >/dev/null; then
  echo "workspace.move_block failed: $response" >&2
  exit 1
fi

report() {
  "$herdr" workspace report-metadata "$1" --source workspace-pins "${@:2}" >/dev/null
}
for id in $(jq -r '.[]' <<<"$pins"); do report "$id" --token pinned=📌; done
for id in $(jq -r '.clear_pin[]' <<<"$plan"); do report "$id" --clear-token pinned; done
for id in $(jq -r '.clear_divider[]' <<<"$plan"); do report "$id" --clear-token pin_divider; done
divider=$(jq -r '.divider // empty' <<<"$plan")
if [ -n "$divider" ]; then report "$divider" --token pin_divider=────────────; fi
