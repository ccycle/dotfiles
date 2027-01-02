#!/usr/bin/env bash
set -euo pipefail

hook="$("$(dirname "$0")/build-bins.sh")/herdr-agent-state"
work=$(mktemp -d /tmp/herdr-agent-state-test.XXXXXX)
trap 'rm -rf "$work"' EXIT
sock="$work/h.sock"

received() {
  local input=$1 status
  shift
  rm -f "$sock"
  : >"$work/got"
  nc -lU "$sock" >"$work/got" &
  local listener=$!
  while [ ! -S "$sock" ]; do /bin/sleep 0.02; done
  printf '%s' "$input" | env -u CURSOR_VERSION HERDR_SOCKET_PATH="$sock" HERDR_PANE_ID=w1:p1 "$@" "$hook" session && status=0 || status=$?
  /bin/sleep 0.1
  kill "$listener" 2>/dev/null || true
  wait "$listener" 2>/dev/null || true
  [ "$status" -eq 0 ] || echo "exit $status"
  cat "$work/got"
}

failures=0
expect_report() {
  local name=$1 filter=$2 input=$3
  shift 3
  if jq -e "$filter" <<<"$(received "$input" "$@")" >/dev/null 2>&1; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}
expect_silent() {
  local name=$1 input=$2 got
  shift 2
  got=$(received "$input" "$@")
  if [ -z "$got" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: $got"
    failures=$((failures + 1))
  fi
}

start='{"hook_event_name":"SessionStart","session_id":"s1","transcript_path":"/t.jsonl","source":"startup"}'
expect_report "reports the session on SessionStart" '
  .method == "pane.report_agent_session"
  and (.id | startswith("herdr:claude:"))
  and .params.pane_id == "w1:p1" and .params.source == "herdr:claude" and .params.agent == "claude"
  and .params.agent_session_id == "s1" and .params.agent_session_path == "/t.jsonl"
  and .params.session_start_source == "startup" and (.params.seq | type == "number")' "$start" HERDR_ENV=1
expect_report "omits empty optional fields" '.params | has("agent_session_path") or has("session_start_source") | not' \
  '{"hook_event_name":"SessionStart","session_id":"s1","transcript_path":"","source":7}' HERDR_ENV=1
expect_silent "ignores other hook events" '{"hook_event_name":"Stop","session_id":"s1"}' HERDR_ENV=1
expect_silent "ignores subagents" '{"hook_event_name":"SessionStart","session_id":"s1","agent_id":"a"}' HERDR_ENV=1
expect_silent "ignores a missing session id" '{"hook_event_name":"SessionStart"}' HERDR_ENV=1
expect_silent "ignores Cursor" "$start" HERDR_ENV=1 CURSOR_VERSION=1
expect_silent "ignores malformed input" 'not json' HERDR_ENV=1
expect_silent "does nothing outside herdr" "$start" HERDR_ENV=0

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
