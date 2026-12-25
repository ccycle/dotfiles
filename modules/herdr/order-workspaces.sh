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
pins_file="${socket%.sock}.pins"
touch "$pins_file"

call() {
  printf '%s\n' "$1" | nc -U -w 2 "$socket"
}

workspaces=$(call '{"id":"list","method":"workspace.list","params":{}}' | jq -c '.result.workspaces')

pins=$(jq -R -s -c --argjson ws "$workspaces" '
  ($ws | map(.workspace_id)) as $open
  | split("\n") | map(select(. != "" and IN($open[]))) | unique' "$pins_file")
unpinned=""
if [ "$command" = pin ]; then
  if jq -e --arg f "$focused" 'index([$f])' <<<"$pins" >/dev/null; then
    unpinned=$focused
    pins=$(jq -c --arg f "$focused" '. - [$f]' <<<"$pins")
  else
    pins=$(jq -c --arg f "$focused" '. + [$f]' <<<"$pins")
  fi
fi
jq -r '.[]' <<<"$pins" >"$pins_file"

order=$(jq -c --arg cmd "$command" --arg f "$focused" --argjson pins "$pins" '
  def prefix: .label | split("[-/ ]"; null)[0];
  def grouped: . as $items
    | ($items | map(prefix) | reduce .[] as $p ([]; if index([$p]) then . else . + [$p] end))
    | [.[] as $g | $items[] | select(prefix == $g)];
  def pinned: .workspace_id | IN($pins[]);
  def settle: sort_by(.pinned | not);
  def step($i; $d): ($i + $d) as $j
    | if $i < 0 or $j < 0 or $j >= length or .[$i].pinned != .[$j].pinned then .
      else .[$i] as $a | .[$i] = .[$j] | .[$j] = $a end;
  def move($d): (map(.id) | index($f)) as $i | if $i == null then . else step($i; $d) end;
  def idkey: [(.workspace_id | length), .workspace_id];
  . as $all
  | (map(select(.worktree.is_linked_worktree == false))
     | group_by(.worktree.repo_key)
     | map({key: .[0].worktree.repo_key, value: (min_by(idkey) | .workspace_id)})
     | from_entries) as $parent
  | def parent: if .worktree.is_linked_worktree == true then $parent[.worktree.repo_key] else null end;
  [ $all[] | select(parent == null) | . as $top
    | ([$all[] | select(parent == $top.workspace_id)]
       | if $cmd == "group" then grouped else . end
       | map({id: .workspace_id, pinned: pinned}) | settle
       | if $cmd == "up" then move(-1) elif $cmd == "down" then move(1) else . end) as $children
    | {id: .workspace_id, label, children: $children,
       pinned: (pinned or ($children | any(.pinned)))} ]
  | if $cmd == "group" then grouped else . end
  | settle
  | if $cmd == "up" then move(-1) elif $cmd == "down" then move(1) else . end
  | [.[] | .id, .children[].id]' <<<"$workspaces")

response=$(call "$(jq -cn --argjson ids "$order" \
  '{id: "move", method: "workspace.move_block", params: {workspace_ids: $ids, before_workspace_id: null}}')")
if jq -e '.error' <<<"$response" >/dev/null; then
  echo "workspace.move_block failed: $response" >&2
  exit 1
fi

for id in $(jq -r '.[]' <<<"$pins"); do
  herdr workspace report-metadata "$id" --source workspace-pins --token pinned=📌 >/dev/null
done
if [ -n "$unpinned" ]; then
  herdr workspace report-metadata "$unpinned" --source workspace-pins --clear-token pinned >/dev/null
fi
