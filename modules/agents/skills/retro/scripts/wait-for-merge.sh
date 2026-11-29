#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: wait-for-merge.sh <pr-number> [--interval <seconds>]

Poll pull request <pr-number> of the current repository's origin until it is
no longer open. The host is taken from origin:

  github.com        gh pr view (state)
  other https host  Forgejo/Gitea API /api/v1/repos/<owner>/<repo>/pulls/<n>

Exit status:
  0  merged
  1  closed without merging
  2  usage error, unsupported origin, or a failed status query
     (e.g. gh cannot read its token because rbw is locked)

--interval defaults to 60 seconds.
EOF
}

die() {
  printf 'wait-for-merge: %s\n' "$*" >&2
  exit 2
}

pr='' interval=60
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
    [ -z "$pr" ] || die "more than one PR number given"
    pr=$1
    shift
    ;;
  esac
done
[[ "$pr" =~ ^[0-9]+$ ]] || die "a numeric <pr-number> is required"
[[ "$interval" =~ ^[0-9]+$ ]] || die "--interval must be a number of seconds"

origin=$(git remote get-url origin 2>/dev/null) || die "no 'origin' remote"
origin=${origin%.git}

case "$origin" in
https://github.com/* | https://*@github.com/* | git@github.com:*)
  command -v gh >/dev/null || die "gh not found in PATH"
  pr_state() {
    case "$(gh pr view "$pr" --json state -q .state)" in
    MERGED) echo merged ;;
    CLOSED) echo closed ;;
    OPEN) echo open ;;
    *) return 1 ;;
    esac
  }
  ;;
https://*)
  host=${origin%/*/*}
  api="$host/api/v1/repos/${origin#"$host"/}/pulls/$pr"
  pr_state() {
    curl -fsS "$api" | jq -er 'if .merged then "merged" else .state end'
  }
  ;;
*) die "unsupported origin: $origin" ;;
esac

while :; do
  state=$(pr_state) || die "could not read the state of PR #$pr"
  case "$state" in
  merged)
    printf 'PR #%s is merged.\n' "$pr"
    exit 0
    ;;
  closed)
    printf 'PR #%s was closed without merging.\n' "$pr"
    exit 1
    ;;
  open) sleep "$interval" ;;
  *) die "unexpected PR state: $state" ;;
  esac
done
