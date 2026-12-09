#!/usr/bin/env bash
set -euo pipefail

[ $# -eq 4 ] || {
  cat >&2 <<'EOF'
usage: rebase-push.sh <worktree> <remote> <base-branch> <verify-command>

Rebase the worktree's branch onto <remote>/<base-branch>, keeping both sides
of a conflict where both sides only inserted lines (none changed or removed
a line of the base), run
<verify-command> in the worktree, and push with --force-with-lease.
Prints the new head on success, otherwise one line saying why.

Exit status:
  0  pushed (or already on top of the base)
  1  not pushed: conflict, verification failed, or the push was rejected
  2  bad arguments
  3  rebase stopped without a conflict, e.g. commit signing failed
  5  not pushed: the remote was unreachable on every push attempt
EOF
  exit 2
}
wt="$1" remote="$2" base="$3" verify="$4"
g() { git -C "$wt" "$@"; }
fail() {
  echo "$*"
  exit 1
}
blocked() {
  echo "$*"
  exit 3
}
unreachable() {
  echo "$*"
  exit 5
}
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

branch="$(g symbolic-ref --short HEAD)" || fail "detached HEAD in $wt"
[ -z "$(g status --porcelain)" ] || fail "uncommitted changes in $wt"
g fetch -q "$remote"
[ "$(g rev-parse HEAD)" = "$(g rev-parse "$remote/$branch")" ] || fail "local $branch differs from $remote/$branch"

adds_only() { ! { diff -a "$tmp/1" "$1" || :; } | grep -q '^<'; }

keep_both_insertions() {
  local f s
  while IFS= read -r f; do
    for s in 1 2 3; do
      g show ":$s:$f" >"$tmp/$s" 2>/dev/null || return 1
    done
    adds_only "$tmp/2" && adds_only "$tmp/3" || return 1
    git merge-file --union -p "$tmp/2" "$tmp/1" "$tmp/3" >"$wt/$f"
    g add -- "$f"
  done < <(g diff --name-only --diff-filter=U)
}

if ! GIT_EDITOR=true g rebase "$remote/$base" >"$tmp/log" 2>&1; then
  while :; do
    conflicted="$(g diff --name-only --diff-filter=U | paste -sd, -)"
    if [ -z "$conflicted" ]; then
      g rebase --abort
      blocked "rebase stopped without a conflict: $(grep -m1 -o 'error: .*' "$tmp/log" || tail -1 "$tmp/log")"
    fi
    keep_both_insertions || {
      g rebase --abort
      fail "conflict in $conflicted"
    }
    GIT_EDITOR=true g rebase --continue >"$tmp/log" 2>&1 && break
  done
fi

(cd "$wt" && bash -c "$verify") >&2 || fail "verification failed after rebase; $branch is rebased locally but not pushed"
connection_error='Failed to connect|Could not resolve host|Could not connect|Connection (refused|timed out|reset)'
push_attempts=3
for ((try = 1; ; try++)); do
  g push -q --force-with-lease "$remote" "$branch" 2>"$tmp/push" && break
  cat "$tmp/push" >&2
  grep -Eq "$connection_error" "$tmp/push" || fail "push of $branch was rejected"
  [ "$try" -lt "$push_attempts" ] || unreachable "push of $branch failed: $remote was unreachable after $push_attempts attempts"
  sleep 1
done
g rev-parse HEAD
