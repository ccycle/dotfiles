#!/usr/bin/env bash
set -euo pipefail
[ $# -eq 3 ] || {
  echo "usage: close-tab-when-removed.sh <tab-id> <branch> <poll-seconds>" >&2
  exit 2
}
tab=$1 branch=$2 interval=$3

until list=$(herdr worktree list) &&
  ! jq -e --arg b "$branch" 'any(.result.worktrees[]; .branch == $b)' <<<"$list" >/dev/null; do
  sleep "$interval"
done
others=$(pgrep -f -- "close-tab-when-removed.sh $tab " | grep -vx "$$" || true)
[ -z "$others" ] || exit 0
herdr tab close "$tab" >/dev/null
