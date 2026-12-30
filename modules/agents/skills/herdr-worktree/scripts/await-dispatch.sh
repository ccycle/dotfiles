#!/usr/bin/env bash
set -euo pipefail
[ $# -eq 2 ] || {
  echo "usage: await-dispatch.sh <branch> <poll-seconds>" >&2
  exit 2
}
branch=$1 interval=$2

agent_state() {
  herdr agent get "$branch" 2>/dev/null | jq -ce '.result.agent | {agent_status, completion_seq: (.completion_seq // 0), state_change_seq, cwd}'
}
worktree_exists() {
  jq -e --argjson s "$start" 'any(.result.worktrees[]; .path == $s.cwd)' <<<"$1" >/dev/null
}

start=$(agent_state) || {
  echo "no agent named $branch" >&2
  exit 2
}
while :; do
  if list=$(herdr worktree list 2>/dev/null); then
    worktree_exists "$list" || {
      echo removed
      exit 0
    }
    now=$(agent_state) || {
      echo exited
      exit 0
    }
    if jq -e --argjson s "$start" '.completion_seq > $s.completion_seq or (.agent_status == "blocked" and .state_change_seq > $s.state_change_seq)' <<<"$now" >/dev/null; then
      jq -r .agent_status <<<"$now"
      exit 0
    fi
  fi
  sleep "$interval"
done
