#!/usr/bin/env bash
set -euo pipefail

hook="$("$(dirname "$0")/build-bins.sh")/closing-question-guard"
work=$(mktemp -d /tmp/closing-question-test.XXXXXX)
trap 'rm -rf "$work"' EXIT

transcript() {
  local final_text=$1 tool=${2:-Bash}
  jq -nc '{type:"user",message:{role:"user",content:"earlier prompt"}}'
  jq -nc '{type:"assistant",message:{role:"assistant",content:[{type:"text",text:"Should I start?"}]}}'
  jq -nc '{type:"user",message:{role:"user",content:"do the task"}}'
  jq -nc --arg t "$tool" '{type:"assistant",message:{role:"assistant",content:[{type:"tool_use",id:"t1",name:$t,input:{}}]}}'
  jq -nc '{type:"user",message:{role:"user",content:[{type:"tool_result",tool_use_id:"t1",content:"ok"}]}}'
  jq -nc --arg t "$final_text" '{type:"assistant",message:{role:"assistant",content:[{type:"text",text:$t}]}}'
}

decision() {
  local active=$1
  shift
  transcript "$@" >"$work/t.jsonl"
  jq -nc --arg p "$work/t.jsonl" --argjson a "$active" '{hook_event_name:"Stop",transcript_path:$p,stop_hook_active:$a}' |
    "$hook" | jq -rs '.[0].decision // "pass"'
}

failures=0
expect() {
  local want=$1 label=$2 got
  shift 2
  got=$(decision "$@")
  if [ "$got" = "$want" ]; then
    printf 'ok   %-5s %s\n' "$got" "$label"
  else
    printf 'FAIL want %s, got %s: %s\n' "$want" "$got" "$label"
    failures=$((failures + 1))
  fi
}

expect block "Japanese plain question" false $'Done.\n\nPR を作りますか？'
expect block "Japanese half-width mark" false $'Done.\n\n進めてよいでしょうか?'
expect block "English should-I" false $'Fixed it.\n\nShould I merge this?'
expect block "English want-me-to" false $'Fixed it.\n\n**Want me to open a PR?**'
expect block "question after a code block" false $'Run:\n\n```\nls\n```\n\nDo you want me to run it?'
expect pass "AskUserQuestion used in the turn" false $'Done.\n\nPR を作りますか？' AskUserQuestion
expect pass "stop_hook_active" true $'Done.\n\nShould I merge this?'
expect pass "question inside a code block" false $'Output:\n\n```\nShould I merge this?\n```'
expect pass "question inside a quote" false $'The user wrote:\n\n> Should I merge this?'
expect pass "question inside inline code" false $'The prompt is `Should I merge this?`'
expect pass "question inside Japanese quotes" false $'通知の文面は「PR を作りますか？」です'
expect pass "question in a heading" false $'## Should I merge this?'
expect pass "question mark in a URL" false $'See https://example.com/search?q=1'
expect pass "question only in an earlier paragraph" false $'Should I merge this?\n\nI merged it; CI is green.'
expect pass "normal report ending" false $'PR #12 is open and CI passed. Next I will merge it with triage.sh.'
expect pass "rhetorical-free Japanese report" false $'PR #12 を作成しました。次は CI の結果を確認します。'

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
