#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: wait-for-merge.sh <pr-number> [--interval <seconds>] [--verify <command>]

Poll pull request <pr-number> of the current repository's origin until it is
no longer open. Once it is merged, fast-forward the checkout of its base
branch with fast-forward-base.sh. The host is taken from origin:

  github.com        gh pr view (state)
  other https host  Forgejo/Gitea API /api/v1/repos/<owner>/<repo>/pulls/<n>

Exit status:
  0  merged
  1  closed without merging
  2  usage error, unsupported origin, or a failed status query
     (e.g. gh cannot read its token because rbw is locked)
  3  merged, but the base branch checkout could not be fast-forwarded
  4  still open, but its base branch has commits its head lacks
     (it can no longer fast-forward; rebase it, then wait again);
     only without --verify
  5  --verify was given, and bringing the PR back on top of its base
     failed: a conflict, a failed <command>, red CI (Forgejo), or a
     blocker only the user can clear (e.g. signing with rbw locked)

--interval defaults to 60 seconds.

With --verify, a PR that falls behind its base is brought back on top of
it, and the wait goes on. Run from the PR's worktree. The PR is never
merged.

  github.com        forgejo-create-pr/scripts/rebase-push.sh: rebase, run
                    <command>, git push --force-with-lease
  other https host  forgejo-create-pr/scripts/mergeable.sh: the same, then
                    wait for green CI on the new head
EOF
}

die() {
  printf 'wait-for-merge: %s\n' "$*" >&2
  exit 2
}

pr='' interval=60 verify=''
while [ $# -gt 0 ]; do
  case "$1" in
  --interval)
    interval=${2:?--interval needs a value}
    shift 2
    ;;
  --verify)
    verify=${2:?--verify needs a command}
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
    [ -z "$pr" ] || die "more than one PR number given"
    pr=$1
    shift
    ;;
  esac
done
[[ $pr =~ ^[0-9]+$ ]] || die "a numeric <pr-number> is required"
[[ $interval =~ ^[0-9]+$ ]] || die "--interval must be a number of seconds"

origin=$(git config --get remote.origin.url) || die "no 'origin' remote"
origin=${origin%.git}
pr_skill="$(dirname "$0")/../../forgejo-create-pr/scripts"

case "$origin" in
https://github.com/* | https://*@github.com/* | git@github.com:*)
  command -v gh >/dev/null || die "gh not found in PATH"
  pr_state() {
    gh pr view "$pr" --json state,baseRefName,headRefOid -q '"\(.state | ascii_downcase) \(.baseRefName) \(.headRefOid)"'
  }
  catch_up() { "$pr_skill/rebase-push.sh" . origin "$base" "$verify"; }
  ;;
https://*)
  host=${origin%/*/*}
  api="$host/api/v1/repos/${origin#"$host"/}/pulls/$pr"
  pr_state() {
    curl -fsS "$api" | jq -er '"\(if .merged then "merged" else .state end) \(.base.ref) \(.head.sha)"'
  }
  catch_up() { "$pr_skill/mergeable.sh" origin "$pr" "$verify"; }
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
    git fetch -q origin "$base" || die "git fetch origin $base failed"
    on_top=0
    git merge-base --is-ancestor FETCH_HEAD "$head" || on_top=$?
    case $on_top in
    0) sleep "$interval" ;;
    1)
      printf 'PR #%s is behind its base %s.\n' "$pr" "$base"
      [ -n "$verify" ] || exit 4
      catch_up || {
        printf 'PR #%s could not be brought back on top of %s.\n' "$pr" "$base"
        exit 5
      }
      sleep "$interval"
      ;;
    *) die "cannot compare PR #$pr head $head with origin/$base" ;;
    esac
    ;;
  *) die "unexpected PR state: $state" ;;
  esac
done
