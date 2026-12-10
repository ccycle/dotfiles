#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

use() { printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"%s","name":"%s","input":{"command":"%s"}}]}}\n' "$1" "$2" "$3"; }
result() { printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"%s"}]},"permissionDecision":%s}\n' "$1" "$2"; }

{
  use t1 Bash "bws secret list"
  result t1 '{"decision":"accept","source":"user_temporary","reasonCode":"rule:userSettings"}'
  use t2 Bash "ls"
  result t2 '{"decision":"accept","source":"config","reasonType":"classifier"}'
  use t3 Bash "git reset --hard"
  result t3 '{"decision":"reject","source":"config","reasonCode":"classifier:auto-mode"}'
  use t4 AskUserQuestion ""
  result t4 '{"decision":"accept","source":"user_temporary","reasonCode":"unknown"}'
} >"$tmp/t.jsonl"

"$here/human-decisions.sh" "$tmp/t.jsonl" >"$tmp/out"
check "lists the human-approved ask" grep -qxF "$(printf 'accept\trule:userSettings\tBash\tbws secret list')" "$tmp/out"
check "lists the rejected call" grep -qxF "$(printf 'reject\tclassifier:auto-mode\tBash\tgit reset --hard')" "$tmp/out"
check "skips auto-approved calls and AskUserQuestion" test "$(wc -l <"$tmp/out")" -eq 2

mkdir -p "$tmp/home/.claude/projects/-p"
cp "$tmp/t.jsonl" "$tmp/home/.claude/projects/-p/sid.jsonl"
check "finds the transcript by session id" test "$(HOME="$tmp/home" CLAUDE_CODE_SESSION_ID=sid "$here/human-decisions.sh" | wc -l)" -eq 2
env -u CLAUDE_CODE_SESSION_ID -u ANTIGRAVITY_CONVERSATION_ID "$here/human-decisions.sh" >"$tmp/none.out" 2>"$tmp/none.err"
check "exits 0 without a session id" test $? -eq 0
check "prints nothing without a session id" test ! -s "$tmp/none.out"
check "explains why without a session id" grep -q ANTIGRAVITY_CONVERSATION_ID "$tmp/none.err"

step() { jq -cn --arg status "$1" --arg content "$2" '{step_index: 1, type: "GENERIC", source: "MODEL", status: $status, content: $content}'; }
{
  jq -cn '{step_index: 0, type: "USER_INPUT", source: "USER_EXPLICIT", status: "DONE", content: "hi"}'
  step DONE 'Created At: x
permission check failed for read_file "/ok": mentioned in output, not an error'
  step ERROR 'Created At: x
Encountered error in step execution: permission check failed for read_file "/a/README.md": Permission prompt for action '"'read_file'"' on target '"'/a/README.md'"' timed out waiting for user '
  step ERROR 'Created At: x
Encountered error in step execution: permission check failed for run_command "rm  -rf x": Permission denied for run_command(rm -rf x)'
  step ERROR 'Created At: x
Encountered error in step execution: file does not exist'
  jq -cn '{step_index: 1, type: "PLANNER_RESPONSE", status: "DONE", tool_calls: [{name: "read_file", args: {Path: "\"/b\""}}, {name: "run_command", args: {CommandLine: "\"echo DENYME\""}}]}'
  step DONE 'Created At: x
ok'
  step ERROR 'Created At: x
Encountered error in step execution: tool call denied by pre-tool hook: probe deny'
} >"$tmp/ag.jsonl"
"$here/human-decisions.sh" "$tmp/ag.jsonl" >"$tmp/ag.out"
check "antigravity: lists the timed-out prompt" grep -qxF "$(printf 'reject\ttimeout\tread_file\t/a/README.md')" "$tmp/ag.out"
check "antigravity: lists the denied prompt" grep -qxF "$(printf 'reject\tdenied\trun_command\trm -rf x')" "$tmp/ag.out"
check "antigravity: lists the call a pre-tool hook denied" grep -qxF "$(printf 'reject\thook\trun_command\techo DENYME')" "$tmp/ag.out"
check "antigravity: skips other errors and successful steps" test "$(wc -l <"$tmp/ag.out")" -eq 3

mkdir -p "$tmp/home/.gemini/antigravity-cli/brain/cid/.system_generated/logs"
cp "$tmp/ag.jsonl" "$tmp/home/.gemini/antigravity-cli/brain/cid/.system_generated/logs/transcript.jsonl"
check "antigravity: finds the transcript by conversation id" test "$(HOME="$tmp/home" ANTIGRAVITY_CONVERSATION_ID=cid env -u CLAUDE_CODE_SESSION_ID "$here/human-decisions.sh" | wc -l)" -eq 3
check "fails on a missing transcript" sh -c '! "$0" /nonexistent.jsonl 2>/dev/null' "$here/human-decisions.sh"

exit "$failures"
