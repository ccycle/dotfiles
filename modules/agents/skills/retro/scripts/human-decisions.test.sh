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
check "fails without a session id" sh -c '! env -u CLAUDE_CODE_SESSION_ID "$0" 2>/dev/null' "$here/human-decisions.sh"
check "fails on a missing transcript" sh -c '! "$0" /nonexistent.jsonl 2>/dev/null' "$here/human-decisions.sh"

exit "$failures"
