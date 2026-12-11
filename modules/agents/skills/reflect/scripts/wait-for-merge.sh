#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: wait-for-merge.sh <pr-number> [--interval <seconds>]

Run from the PR's worktree. Poll pull request <pr-number> of the current
repository's origin until it is no longer open, and print its base branch
once it is merged; then fast-forward it with fast-forward-base.sh.
Strictly watches PR state: never rebases, force-pushes, or merges when the
base branch moves. The host is taken from origin:

  github.com        gh pr view (state)
  other https host  Forgejo/Gitea API /api/v1/repos/<owner>/<repo>/pulls/<n>

Exit status:
  0  merged (the last line names the base branch)
  1  closed without merging
  2  usage error, unsupported origin, or repeated failed status queries in a
     row (e.g. gh cannot read its token because rbw is locked); a single
     failed query is retried after the interval

--interval defaults to 60 seconds.
EOF
}

die() {
  printf 'wait-for-merge: %s\n' "$*" >&2
  exit 2
}

pr='' nargs=0 interval=60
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
    *) die "unexpected argument: $1" ;;
    esac
    shift
    ;;
  esac
done
[[ $pr =~ ^[0-9]+$ ]] || die "a numeric <pr-number> is required"
[[ $interval =~ ^[0-9]+$ ]] || die "--interval must be a number of seconds"

origin=$(git config --get remote.origin.url) || die "no 'origin' remote"
origin=${origin%.git}

case "$origin" in
https://github.com/* | https://*@github.com/* | git@github.com:*)
  command -v gh >/dev/null || die "gh not found in PATH"
  pr_state() {
    gh pr view "$pr" --json state,baseRefName -q '"\(.state | ascii_downcase) \(.baseRefName)"'
  }
  ;;
https://*)
  host=${origin%/*/*}
  api="$host/api/v1/repos/${origin#"$host"/}/pulls/$pr"
  pr_state() {
    curl -fsS "$api" | jq -er '"\(if .merged then "merged" else .state end) \(.base.ref)"'
  }
  ;;
*) die "unsupported origin: $origin" ;;
esac

max_consecutive_failed_polls=3
failed_polls=0
while :; do
  if ! pr_info=$(pr_state); then
    failed_polls=$((failed_polls + 1))
    [ "$failed_polls" -lt "$max_consecutive_failed_polls" ] ||
      die "could not read the state of PR #$pr $failed_polls times in a row"
    printf 'wait-for-merge: could not read the state of PR #%s; retrying in %ss\n' "$pr" "$interval" >&2
    sleep "$interval"
    continue
  fi
  failed_polls=0
  read -r state base <<<"$pr_info"
  case "$state" in
  merged)
    printf 'PR #%s is merged into %s.\n' "$pr" "$base"
    exit 0
    ;;
  closed)
    printf 'PR #%s was closed without merging.\n' "$pr"
    exit 1
    ;;
  open)
    sleep "$interval"
    ;;
  *) die "unexpected PR state: $state" ;;
  esac
done
