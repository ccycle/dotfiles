#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: wait-for-merge.sh <remote> <pr-number> [--interval <seconds>]

Run from the PR's worktree. Poll pull request <pr-number> on the forge that
<remote> (the remote the PR's branch was pushed to, e.g. origin or forgejo)
points at until it is no longer open, and print its base branch once it is
merged; then fast-forward it with fast-forward-base.sh <remote> <base>.
Strictly watches PR state: never rebases, force-pushes, or merges when the
base branch moves. The host is taken from <remote>'s URL:

  github.com        gh pr view (state)
  other https host  Forgejo/Gitea API /api/v1/repos/<owner>/<repo>/pulls/<n>

Exit status:
  0  merged (the last line names the base branch)
  1  closed without merging
  2  usage error, unknown or unsupported remote, or repeated failed status queries in a
     row (e.g. gh cannot read its token because rbw is locked); a single
     failed query is retried after the interval

--interval defaults to 60 seconds.
EOF
}

die() {
  printf 'wait-for-merge: %s\n' "$*" >&2
  exit 2
}

remote='' pr='' nargs=0 interval=60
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
    0) remote=$1 ;;
    1) pr=$1 ;;
    *) die "unexpected argument: $1" ;;
    esac
    shift
    ;;
  esac
done
[ -n "$remote" ] && [[ $pr =~ ^[0-9]+$ ]] || die "<remote> and a numeric <pr-number> are required; remotes: $(git remote | paste -sd ' ' -)"
[[ $interval =~ ^[0-9]+$ ]] || die "--interval must be a number of seconds"

url=$(git config --get "remote.$remote.url") || die "no remote '$remote'; remotes: $(git remote | paste -sd ' ' -)"
url=${url%.git}

case "$url" in
https://github.com/* | https://*@github.com/* | git@github.com:*)
  command -v gh >/dev/null || die "gh not found in PATH"
  repo=${url#*github.com[:/]}
  pr_state() {
    gh pr view "$pr" -R "$repo" --json state,baseRefName -q '"\(.state | ascii_downcase) \(.baseRefName)"'
  }
  ;;
https://*)
  api="$("$(dirname "$0")/../../forgejo-create-pr/scripts/api-url.sh" "$remote")/pulls/$pr" || exit 2
  pr_state() {
    curl -fsS "$api" | jq -er '"\(if .merged then "merged" else .state end) \(.base.ref)"'
  }
  ;;
*) die "unsupported URL of remote '$remote': $url" ;;
esac

sync_herdr_attachments() {
  command -v herdr-attachments >/dev/null || return 0
  herdr-attachments sync --force --cwd "$PWD" >/dev/null 2>&1 ||
    printf 'wait-for-merge: herdr-attachments sync failed; the sidebar badge may be stale\n' >&2
}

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
    sync_herdr_attachments
    printf 'PR #%s is merged into %s.\n' "$pr" "$base"
    exit 0
    ;;
  closed)
    sync_herdr_attachments
    printf 'PR #%s was closed without merging.\n' "$pr"
    exit 1
    ;;
  open)
    sleep "$interval"
    ;;
  *) die "unexpected PR state: $state" ;;
  esac
done
