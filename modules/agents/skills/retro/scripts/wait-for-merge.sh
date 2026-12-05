#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: wait-for-merge.sh <pr-number> <verify-command> [--interval <seconds>]

Run from the PR's worktree. Poll pull request <pr-number> of the current
repository's origin until it is no longer open. Once it is merged,
fast-forward the checkout of its base branch with fast-forward-base.sh.
Whenever the base moves past the PR's head, rebase the branch, run
<verify-command>, force-push it, and keep waiting, however often the base
moves again; never merge. The host is
taken from origin:

  github.com        gh pr view (state); rebase with rebase-push.sh
  other https host  Forgejo/Gitea API /api/v1/repos/<owner>/<repo>/pulls/<n>;
                    rebase with mergeable.sh, which also waits for green CI

Exit status:
  0  merged
  1  closed without merging
  2  usage error, unsupported origin, or a failed status query
     (e.g. gh cannot read its token because rbw is locked)
  3  merged, but the base branch checkout could not be fast-forwarded
  4  still open, and the rebase onto its moved base failed: conflict,
     <verify-command> failed, push rejected, or CI red
  5  still open, and the rebase is blocked on the user: commit signing
     failed (rbw locked?) or CI did not run

--interval defaults to 60 seconds.
EOF
}

die() {
  printf 'wait-for-merge: %s\n' "$*" >&2
  exit 2
}

pr='' verify='' nargs=0 interval=60
while [ $# -gt 0 ]; do
  case "$1" in
  --interval)
    interval=${2:?--interval needs a value}
    shift 2
    ;;
  -h | --help)
    usage
    exit 0
    ;;
  -*)
    usage >&2
    die "unknown option: $1"
    ;;
  *)
    case $((nargs++)) in
    0) pr=$1 ;;
    1) verify=$1 ;;
    *) die "unexpected argument: $1" ;;
    esac
    shift
    ;;
  esac
done
[[ $pr =~ ^[0-9]+$ ]] || die "a numeric <pr-number> is required"
[ -n "$verify" ] || die "a <verify-command> is required"
[[ $interval =~ ^[0-9]+$ ]] || die "--interval must be a number of seconds"

skills="$(cd "$(dirname "$0")/../.." && pwd)"
origin=$(git config --get remote.origin.url) || die "no 'origin' remote"
origin=${origin%.git}

case "$origin" in
https://github.com/* | https://*@github.com/* | git@github.com:*)
  command -v gh >/dev/null || die "gh not found in PATH"
  rebase_onto_base() {
    "$skills/forgejo-create-pr/scripts/rebase-push.sh" . origin "$base" "$verify"
  }
  pr_state() {
    gh pr view "$pr" --json state,baseRefName,headRefOid -q '"\(.state | ascii_downcase) \(.baseRefName) \(.headRefOid)"'
  }
  ;;
https://*)
  host=${origin%/*/*}
  api="$host/api/v1/repos/${origin#"$host"/}/pulls/$pr"
  rebase_onto_base() {
    "$skills/forgejo-create-pr/scripts/mergeable.sh" origin "$pr" "$verify"
  }
  pr_state() {
    curl -fsS "$api" | jq -er '"\(if .merged then "merged" else .state end) \(.base.ref) \(.head.sha)"'
  }
  ;;
*) die "unsupported origin: $origin" ;;
esac

while :; do
  pr_info=$(pr_state) || die "could not read the state of PR #$pr"
  read -r state base head <<<"$pr_info"
  case "$state" in
  merged)
    printf 'PR #%s is merged into %s.\n' "$pr" "$base"
    "$(dirname "$0")/fast-forward-base.sh" "$base" || exit 3
    exit 0
    ;;
  closed)
    printf 'PR #%s was closed without merging.\n' "$pr"
    exit 1
    ;;
  open)
    "$skills/forgejo-create-pr/scripts/git-fetch-retry.sh" origin "$base" || die "git fetch origin $base failed"
    on_top=0
    git merge-base --is-ancestor FETCH_HEAD "$head" || on_top=$?
    case $on_top in
    0) sleep "$interval" ;;
    1)
      printf 'PR #%s is behind its base %s; rebasing.\n' "$pr" "$base"
      [ "$(git rev-parse HEAD)" = "$head" ] || die "run from the worktree of PR #$pr (HEAD is not its head $head)"
      "$skills/forgejo-create-pr/scripts/signing-ready.sh" || exit 5
      rebased=0
      rebase_onto_base || rebased=$?
      case $rebased in
      0 | 4) ;;
      1) exit 4 ;;
      3) exit 5 ;;
      *) die "rebasing PR #$pr onto $base failed" ;;
      esac
      ;;
    *) die "cannot compare PR #$pr head $head with origin/$base" ;;
    esac
    ;;
  *) die "unexpected PR state: $state" ;;
  esac
done
