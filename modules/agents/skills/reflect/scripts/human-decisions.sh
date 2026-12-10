#!/usr/bin/env bash
set -euo pipefail

if [ $# -ge 1 ]; then
  transcript="$1"
elif [ -n "${CLAUDE_CODE_SESSION_ID:-}" ]; then
  matches=("$HOME"/.claude/projects/*/"$CLAUDE_CODE_SESSION_ID".jsonl)
  transcript="${matches[0]}"
elif [ -n "${ANTIGRAVITY_CONVERSATION_ID:-}" ]; then
  transcript="$HOME/.gemini/antigravity-cli/brain/$ANTIGRAVITY_CONVERSATION_ID/.system_generated/logs/transcript.jsonl"
else
  echo "human-decisions: neither CLAUDE_CODE_SESSION_ID nor ANTIGRAVITY_CONVERSATION_ID is set; pass the transcript .jsonl path to list permission decisions" >&2
  exit 0
fi
[ -f "$transcript" ] || {
  echo "transcript not found: $transcript" >&2
  exit 2
}

jq -rs '
  def oneline: gsub("\\s+"; " ") | .[0:160];
  def claude_code:
    (map(select(.type == "assistant") | .message.content[]? | select(.type == "tool_use")
         | {key: .id, value: {name, what: (.input.command // .input.file_path // "")}})
     | from_entries) as $uses
    | .[]
    | select(.permissionDecision.source == "user_temporary" or .permissionDecision.decision == "reject")
    | .permissionDecision as $d
    | $uses[.message.content[0].tool_use_id]
    | select(. != null and .name != "AskUserQuestion")
    | [$d.decision, ($d.reasonCode // $d.reasonType // ""), .name, (.what | oneline)];
  def antigravity:
    (reduce (to_entries[] | select(.value.type == "PLANNER_RESPONSE")) as $p ({};
       reduce ($p.value.tool_calls // [] | to_entries[]) as $c (.;
         .["\($p.key + 1 + $c.key)"] = $c.value))) as $call_at
    | to_entries[]
    | select(.value.type == "GENERIC" and .value.status == "ERROR")
    | $call_at["\(.key)"] as $call
    | (.value.content // "")
    | if test("tool call denied by pre-tool hook") then
        $call | select(. != null)
        | ["reject", "hook", .name,
           (.args | (.CommandLine // .Path // .AbsolutePath // .TargetFile // "\"\"") | (fromjson? // .) | oneline)]
      else
        capture("permission check failed for (?<name>\\S+) \"(?<what>.*)\": (?<why>.*)")
        | ["reject", (if (.why | test("timed out")) then "timeout" else "denied" end), .name, (.what | oneline)]
      end;
  if (.[0] // {} | has("step_index")) then antigravity else claude_code end
  | @tsv
' "$transcript"
