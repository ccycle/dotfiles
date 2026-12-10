#!/usr/bin/env bash
set -uo pipefail

[ $# -eq 3 ] || {
  cat >&2 <<'EOF'
usage: mergeable.sh <remote> <pr-number> <verify-command>

Run from the PR's worktree. Decide whether the Forgejo PR can be merged by
fast-forward and print one verdict line. A PR behind its base is rebased
(rebase-push.sh, with <verify-command> before the push) and CI is awaited on
the new head, up to max_rebases times. Never merges.

Exit status:
  0  mergeable (fast-forward)
  1  not mergeable: merged/closed, CI failed, conflict, or verification failed
  2  inconclusive: bad arguments, PR or API unreadable, wrong branch,
     remote unreachable when pushing the rebased branch
  3  blocked on the user: signing failed (rbw locked?), CI not running
  4  base moved again: still behind the base after max_rebases rebases that
     each passed verification; rerun to keep rebasing
  5  CI cancelled (no run failed): not a code failure; push a new commit to
     rerun it, or wait
EOF
  exit 2
}
remote="$1" n="$2" verify="$3" pushed=""
here="$(cd "$(dirname "$0")" && pwd)"
api="$("$here/api-url.sh" "$remote")" || exit 2
max_rebases=3
ci_timeout_seconds=480
no_runs_timeout_seconds=60

verdict() {
  echo "$2"
  exit "$1"
}

for ((rebases = 0; ; rebases++)); do
  pr="$(curl -fsS "$api/pulls/$n")" || verdict 2 "inconclusive: cannot read PR #$n from $api"
  IFS=$'\t' read -r state merged sha branch base < <(jq -r '[.state, .merged, .head.sha, .head.ref, .base.ref] | @tsv' <<<"$pr")
  [ -n "${base:-}" ] || verdict 2 "inconclusive: PR #$n response lacks state/head/base: $pr"
  [ "$merged" = false ] || verdict 1 "not mergeable: PR #$n is already merged"
  [ "$state" = open ] || verdict 1 "not mergeable: PR #$n is $state"
  "$here/git-fetch-retry.sh" "$remote" || verdict 2 "inconclusive: git fetch $remote failed"
  sha="${pushed:-$sha}"

  if git merge-base --is-ancestor "$remote/$base" "$sha"; then
    "$here/wait-for-ci.sh" "$remote" "$sha" "$ci_timeout_seconds" "$no_runs_timeout_seconds" >&2
    ci=$?
    case $ci in
    0) verdict 0 "mergeable (fast-forward): PR #$n head $sha is on top of $remote/$base and CI is green" ;;
    1 | 6)
      head="$(curl -fsS "$api/pulls/$n" | jq -r .head.sha)" || verdict 2 "inconclusive: cannot re-read PR #$n head from $api"
      if [ "$head" = "$sha" ]; then
        [ "$ci" = 1 ] && verdict 1 "not mergeable: CI failed on $sha"
        verdict 5 "not mergeable: CI cancelled (no run failed) on $sha: push a new commit to rerun it, or wait; not a code failure"
      fi
      pushed="" rebases=$((rebases - 1))
      continue
      ;;
    3) verdict 3 "blocked: no CI run appeared for $sha (CI not triggered?)" ;;
    4) verdict 3 "blocked: CI not running on $sha after ${ci_timeout_seconds}s (runner stuck?)" ;;
    5) verdict 2 "inconclusive: Forgejo API unreachable for ${ci_timeout_seconds}s while waiting for CI on $sha (outage?)" ;;
    *) verdict 2 "inconclusive: wait-for-ci.sh failed on $sha" ;;
    esac
  fi

  [ "$rebases" -lt "$max_rebases" ] || verdict 4 "base moved again: still behind $remote/$base after $max_rebases rebases"
  [ "$(git symbolic-ref --short HEAD 2>/dev/null)" = "$branch" ] || verdict 2 "inconclusive: run from the worktree of PR #$n's branch $branch"
  out="$("$here/rebase-push.sh" . "$remote" "$base" "$verify")"
  case $? in
  0) pushed="$out" ;;
  3) verdict 3 "blocked: $out" ;;
  5) verdict 2 "inconclusive: $out" ;;
  *) verdict 1 "not mergeable: $out" ;;
  esac
done
