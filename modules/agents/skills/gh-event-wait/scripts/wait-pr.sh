#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: wait-pr.sh <pr-url> <timeout-seconds> [--until checks|merge|review] [--interval <seconds>]

Block until the GitHub pull request reaches the --until condition (default: checks),
is merged or closed, or the timeout passes. Waits on `gh event listen`; when that
is unavailable, says so on stderr and polls every --interval seconds (default: 60).

Exit status:
  0  checks: every check passed; review: a new review or comment arrived
  1  checks: a check failed or was cancelled
  2  usage error, or the PR could not be read 3 times in a row
  3  the PR was merged or closed (stdout says which)
  8  timeout
USAGE
}

die() {
  printf 'wait-pr: %s\n' "$*" >&2
  exit 2
}

url='' timeout='' nargs=0 until_=checks interval=60
while [ $# -gt 0 ]; do
  case "$1" in
  --until)
    until_=${2:?--until needs a value}
    shift 2
    ;;
  --interval)
    interval=${2:?--interval needs a value}
    shift 2
    ;;
  -h | --help)
    usage
    exit 0
    ;;
  -*) die "unknown option: $1" ;;
  *)
    case $((nargs++)) in
    0) url=$1 ;;
    1) timeout=$1 ;;
    *) die "unexpected argument: $1" ;;
    esac
    shift
    ;;
  esac
done
[[ $url == https://*/pull/* && $timeout =~ ^[0-9]+$ && $interval =~ ^[1-9][0-9]*$ ]] ||
  die "a pull request URL, a timeout in seconds and a positive --interval are required (see --help)"

events=com.github.pull_request.state.changed.v1
case "$until_" in
checks) events+=,com.github.pull_request.check_suite.status.changed.v1,com.github.pull_request.head.changed.v1 ;;
review) events+=,com.github.pull_request.review.submitted.v1,com.github.pull_request.comment.created.v1 ;;
merge) ;;
*) die "--until must be checks, merge or review" ;;
esac

tmp=$(mktemp -d)
listener=''
cleanup() {
  [ -z "$listener" ] || kill "$listener" 2>/dev/null || true
  rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

finish() {
  printf '%s\n' "$2"
  exit "$1"
}

failed_reads=0
baseline=''
read_failed() {
  failed_reads=$((failed_reads + 1))
  [ "$failed_reads" -lt 3 ] || die "could not read $url $failed_reads times in a row: $(cat "$tmp/err")"
}

check_pr() {
  local info state activity buckets
  info=$(gh pr view "$url" --json state,reviews,comments -q '"\(.state) \((.reviews | length) + (.comments | length))"' 2>"$tmp/err") || {
    read_failed
    return 0
  }
  read -r state activity <<<"$info"
  case "$state" in
  MERGED | CLOSED) finish 3 "PR $state: $url" ;;
  esac
  case "$until_" in
  review)
    baseline=${baseline:-$activity}
    [ "$activity" -le "$baseline" ] || finish 0 "new review or comment: $url"
    ;;
  checks)
    if ! buckets=$(gh pr checks "$url" --json bucket -q '.[].bucket' 2>"$tmp/err"); then
      grep -q '^no checks reported' "$tmp/err" || {
        read_failed
        return 0
      }
      buckets=pending
    fi
    if [ -n "$buckets" ] && ! grep -qx pending <<<"$buckets"; then
      ! grep -qxE 'fail|cancel' <<<"$buckets" || finish 1 "checks failed: $url"
      finish 0 "checks passed: $url"
    fi
    ;;
  esac
  failed_reads=0
}

deadline=$((SECONDS + timeout))
expire_if_due() {
  [ "$SECONDS" -ge "$deadline" ] || return 0
  check_pr
  finish 8 "timed out after ${timeout}s: $url"
}

listen() {
  local line rc=0 wait_ remaining=$((deadline - SECONDS))
  [ "$remaining" -gt 0 ] || return 0
  mkfifo "$tmp/events"
  gh event listen --resource "$url" --event "$events" --follow --timeout "${remaining}s" >"$tmp/events" 2>&1 &
  listener=$!
  while :; do
    remaining=$((deadline - SECONDS))
    [ "$remaining" -gt 0 ] || break
    wait_=$((interval * 10))
    if IFS= read -r -t $((remaining < wait_ ? remaining : wait_)) line; then
      printf '%s\n' "$line" >>"$tmp/log"
      while IFS= read -r -t 1 line; do printf '%s\n' "$line" >>"$tmp/log"; done
    fi
    kill -0 "$listener" 2>/dev/null || break
    check_pr
  done <"$tmp/events"
  kill "$listener" 2>/dev/null || true
  wait "$listener" || rc=$?
  listener=''
  if [ "$rc" -eq 8 ] || [ "$SECONDS" -ge "$deadline" ]; then return 0; fi
  printf 'wait-pr: gh event listen unavailable (exit %s); polling every %ss. gh said:\n' "$rc" "$interval" >&2
  cat "$tmp/log" >&2
}

check_pr
listen
while :; do
  expire_if_due
  check_pr
  remaining=$((deadline - SECONDS))
  [ "$remaining" -le 0 ] || sleep $((remaining < interval ? remaining : interval))
done
