#!/usr/bin/env bash
set -euo pipefail

for tool in herdr herdr-attachments jq fzf; do
  command -v "$tool" >/dev/null || {
    echo "herdr-side: required command '$tool' is not on PATH" >&2
    exit 127
  }
done

url=${1-}

agents=$(herdr agent list | jq -c '.result.agents')
labels=$(herdr workspace list | jq -c '[.result.workspaces[] | {key: .workspace_id, value: (.label // .workspace_id)}] | from_entries')

matched='[]'
if [ -n "$url" ]; then
  matched=$(herdr-attachments find --json -- "$url" | jq -c '[.[].workspace_id | select(. != null)] | unique')
fi

in_matched=$(jq -c --argjson ids "$matched" '[.[] | select(.workspace_id as $w | $ids | index($w))]' <<<"$agents")
if [ "$(jq length <<<"$in_matched")" -gt 0 ]; then
  candidates=$in_matched
else
  echo "herdr-side: no agent in a workspace attached to ${url:-(no URL)}; choose one" >&2
  candidates=$agents
fi

case $(jq length <<<"$candidates") in
0)
  echo "herdr-side: herdr has no agents" >&2
  exit 1
  ;;
1)
  pane=$(jq -r '.[0].pane_id' <<<"$candidates")
  ;;
*)
  pane=$(jq -r --argjson labels "$labels" \
    '.[] | [.pane_id, (.name // .agent), ($labels[.workspace_id] // .workspace_id), .agent_status, (.terminal_title_stripped // "")] | @tsv' \
    <<<"$candidates" | fzf --delimiter='\t' --with-nth=2.. --prompt='agent> ' | cut -f1)
  ;;
esac

exec herdr agent attach "$pane"
