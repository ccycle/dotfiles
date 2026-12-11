#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
Usage: wait-for-ci.sh <remote> <commit> <timeout-seconds> <no-runs-timeout-seconds>

Block until the newest Forgejo Actions run of every workflow triggered by
<commit> is in a terminal state (success, failure, cancelled, skipped), then
print those runs and the log API URL of each of their jobs. <remote> must
have an https URL.

Exit status:
  0  every run succeeded or was skipped
  1  at least one run failed
  2  bad arguments
  3  no run for <commit> appeared within <no-runs-timeout-seconds>
  4  a run was still not terminal after <timeout-seconds>
  5  the Forgejo API stayed unreachable until <timeout-seconds>
  6  no run failed, but at least one was cancelled (stopped by the server or
     runner): not a code failure; push a new commit to rerun it, or wait
EOF
  exit 2
}

[ $# -eq 4 ] || usage
timeout_seconds="$3"
no_runs_timeout_seconds="$4"
[[ $timeout_seconds =~ ^[0-9]+$ && $no_runs_timeout_seconds =~ ^[0-9]+$ ]] || usage
api_url="$("$(dirname "$0")/api-url.sh" "$1")"
runs_url="$api_url/actions/runs"
sha="$(git rev-parse --verify "$2^{commit}")"
poll_interval_seconds=10

poll_runs() {
  local body full
  body="$(curl -fsS "$runs_url?head_sha=$sha&limit=50")" || return
  returned="$(jq '.workflow_runs | length' <<<"$body")"
  full="$(jq -r --arg sha "$sha" '
    .workflow_runs | map(select(.commit_sha == $sha)) | group_by(.workflow_id) | map(max_by(.id)) | sort_by(.workflow_id)[]
    | "\(.status)\t\(.workflow_id)\t\(.html_url)\t\(.created)\t\(.id)"' <<<"$body")"
  judged="$(cut -f1-3 <<<"$full")"
  created_times="$(cut -f3,4 <<<"$full")"
  run_ids="$(cut -f5 <<<"$full")"
  summary="server returned $returned runs, $(jq --arg sha "$sha" '[.workflow_runs[] | select(.commit_sha == $sha)] | length' <<<"$body") of them for $sha"
}

print_log_urls() {
  local run_id lines
  for run_id in $run_ids; do
    if lines="$(curl -fsS "$runs_url/$run_id/jobs" | jq -r --arg api "$api_url" --arg run "$run_id" '.[] | "log: \($api)/actions/jobs/\(.id)/logs (run \($run), job \(.name))"')"; then
      echo "$lines"
    else
      echo "warning: could not list the jobs of run $run_id" >&2
    fi
  done
}

report_evidence() {
  [ -n "${first_summary:-}" ] || return 0
  {
    echo "evidence: first poll: $first_summary"
    echo "evidence: last poll: $summary"
    [ -z "$created_times" ] || sed 's/^/evidence: judged run /; s/\t/ created /' <<<"$created_times"
  } >&2
}

verdict() {
  awk -F'\t' '
    $1 !~ /^(success|failure|cancelled|skipped)$/ { pending = 1 }
    $1 == "failure" { failed = 1 }
    $1 == "cancelled" { cancelled = 1 }
    END { print pending ? "pending" : failed ? "failed" : cancelled ? "cancelled" : "passed" }'
}

trap report_evidence EXIT
start="$SECONDS"
while :; do
  elapsed=$((SECONDS - start))
  if ! poll_runs; then
    if [ "$elapsed" -ge "$timeout_seconds" ]; then
      echo "error: Forgejo API unreachable at $runs_url for ${elapsed}s" >&2
      exit 5
    fi
    sleep "$poll_interval_seconds"
    continue
  fi
  first_summary="${first_summary:-$summary}"
  runs="$judged"
  if [ -z "$runs" ]; then
    if [ "$elapsed" -ge "$no_runs_timeout_seconds" ]; then
      echo "error: no CI run for $sha at $runs_url after ${elapsed}s" >&2
      exit 3
    fi
  else
    state="$(verdict <<<"$runs")"
    case "$state" in
    passed)
      echo "$runs"
      print_log_urls
      echo "CI passed for $sha after ${elapsed}s"
      exit 0
      ;;
    failed)
      echo "$runs"
      print_log_urls
      echo "CI failed for $sha after ${elapsed}s"
      exit 1
      ;;
    cancelled)
      echo "$runs"
      print_log_urls
      echo "CI cancelled (no run failed) for $sha after ${elapsed}s: push a new commit to rerun it, or wait; not a code failure"
      exit 6
      ;;
    esac
    if [ "$elapsed" -ge "$timeout_seconds" ]; then
      echo "$runs" >&2
      print_log_urls >&2
      echo "error: CI for $sha still not finished after ${elapsed}s" >&2
      exit 4
    fi
  fi
  sleep "$poll_interval_seconds"
done
