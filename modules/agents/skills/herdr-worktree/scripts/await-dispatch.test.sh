#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'pkill -f -- "await-dispatch.sh feat-$$" 2>/dev/null; rm -rf "$tmp"' EXIT
failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

mkdir -p "$tmp/bin"
cat >"$tmp/bin/herdr" <<'SH'
#!/bin/sh
case "$1 $2" in
"worktree list")
  echo >>"$POLLS"
  list=$(sed 's|.*|{"branch":"&","path":"/wt/&"}|' "$BRANCHES" | paste -sd, -)
  [ ! -e "$DETACHED" ] || list=$(sed 's|.*|{"is_detached":true,"path":"/wt/&"}|' "$BRANCHES" | paste -sd, -)
  [ ! -e "$DOWN" ] || exit 1
  printf '{"result":{"worktrees":[%s]}}' "$list" ;;
"agent get")
  agent=$(cat "$AGENT" 2>/dev/null) || { echo '{"error":{"code":"agent_not_found"}}'; exit 1; }
  printf '{"result":{"agent":%s}}' "$agent" ;;
*) exit 1 ;;
esac
SH
chmod +x "$tmp/bin/herdr"
export PATH="$tmp/bin:$PATH" BRANCHES="$tmp/branches" AGENT="$tmp/agent" DOWN="$tmp/down" POLLS="$tmp/polls" DETACHED="$tmp/detached"
b="feat-$$"

state() {
  printf '{"agent_status":"%s","completion_seq":%s,"state_change_seq":%s,"cwd":"/wt/%s"}' "$1" "$2" "$3" "$b" >"$AGENT.next"
  mv "$AGENT.next" "$AGENT"
}
await() {
  rm -f "$tmp/out" "$POLLS"
  "$here/await-dispatch.sh" "$b" 0.1 >"$tmp/out" 2>&1 &
  for _ in $(seq 100); do
    [ -s "$POLLS" ] && break
    sleep 0.1
  done
  sleep 0.5
}
pending() { [ ! -s "$tmp/out" ]; }
eventually_prints() {
  local i
  for i in $(seq 300); do
    [ "$(cat "$tmp/out" 2>/dev/null)" = "$1" ] && return
    sleep 0.1
  done
  return 1
}

printf 'main\n%s\n' "$b" >"$BRANCHES"
state working 0 1
await
check "waits while the agent works" pending
state idle 2 2
check "reports a finished turn" eventually_prints idle

state idle 2 2
await
check "does not report the turn that had already finished" pending
state done 2 3
check "ignores a seen/unseen flip with no new turn" pending
state blocked 2 4
check "reports a new question" eventually_prints blocked

await
check "does not report a question that was already pending" pending
state working 2 5
state done 3 6
check "reports the next finished turn after a question" eventually_prints done

state working 3 7
touch "$DETACHED"
await
check "keeps waiting on a detached worktree" pending
rm "$DETACHED"

await
touch "$DOWN"
printf 'main\n' >"$BRANCHES"
sleep 0.5
check "keeps waiting while herdr cannot list worktrees" pending
rm "$DOWN"
check "reports a removed worktree" eventually_prints removed

printf 'main\n%s\n' "$b" >"$BRANCHES"
state working 3 7
await
rm "$AGENT"
check "reports an agent that exited in a kept worktree" eventually_prints exited

check "refuses an unknown agent" bash -c '! "$0" "$1" 0.1 2>/dev/null' "$here/await-dispatch.sh" "$b"
check "refuses missing arguments" bash -c '! "$0" "$1" 2>/dev/null' "$here/await-dispatch.sh" "$b"

exit "$failures"
