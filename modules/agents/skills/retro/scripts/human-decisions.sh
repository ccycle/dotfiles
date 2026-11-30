#!/usr/bin/env bash
set -euo pipefail

if [ $# -ge 1 ]; then
  transcript="$1"
else
  : "${CLAUDE_CODE_SESSION_ID:?set CLAUDE_CODE_SESSION_ID or pass the transcript .jsonl path}"
  matches=("$HOME"/.claude/projects/*/"$CLAUDE_CODE_SESSION_ID".jsonl)
  transcript="${matches[0]}"
fi
[ -f "$transcript" ] || {
  echo "transcript not found: $transcript" >&2
  exit 2
}

jq -rs '
  (map(select(.type == "assistant") | .message.content[]? | select(.type == "tool_use")
       | {key: .id, value: {name, what: (.input.command // .input.file_path // "")}})
   | from_entries) as $uses
  | .[]
  | select(.permissionDecision.source == "user_temporary" or .permissionDecision.decision == "reject")
  | .permissionDecision as $d
  | $uses[.message.content[0].tool_use_id]
  | select(. != null and .name != "AskUserQuestion")
  | [$d.decision, ($d.reasonCode // $d.reasonType // ""), .name, (.what | gsub("\\s+"; " ") | .[0:160])]
  | @tsv
' "$transcript"
