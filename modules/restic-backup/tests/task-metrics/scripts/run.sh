#!/usr/bin/env bash
set -euo pipefail

module_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
# shellcheck source=/dev/null
. "$module_dir/task-metrics.sh"

value() { sed -n "s/^$1{task=\"backup\"} //p" "$dir/restic_backup.prom"; }
expect() { [ "$2" = "$3" ] || {
  echo "FAIL $1: got '$2', want '$3'"
  exit 1
}; }

record_task_metrics backup "$dir" 100 1
expect "first failure has no last-success series" "$(value restic_task_last_success_timestamp_seconds)" ""
expect "first failure exit code" "$(value restic_task_exit_code)" "1"

record_task_metrics backup "$dir" 100 0
success=$(value restic_task_last_success_timestamp_seconds)
expect "success exit code" "$(value restic_task_exit_code)" "0"
[ -n "$success" ] || {
  echo "FAIL success must set last-success"
  exit 1
}

record_task_metrics backup "$dir" 200 2
expect "failure after success keeps last-success" "$(value restic_task_last_success_timestamp_seconds)" "$success"
expect "failure after success exit code" "$(value restic_task_exit_code)" "2"
expect "start timestamp" "$(value restic_task_start_timestamp_seconds)" "200"

bash -c '
  set -euo pipefail
  . "$1/task-metrics.sh"
  trap '\''rc=$?; record_task_metrics backup "$2" 400 "$rc"'\'' EXIT
  kill -TERM $$
  sleep 5
' _ "$module_dir" "$dir" || true
expect "SIGTERM exit code" "$(value restic_task_exit_code)" "143"
expect "SIGTERM keeps last-success" "$(value restic_task_last_success_timestamp_seconds)" "$success"
set -m
bash -c '
  set -euo pipefail
  . "$1/task-metrics.sh"
  arm_deadline backup "$2" 500 1
  bash -c "trap \"\" TERM; exec sleep 4"
' _ "$module_dir" "$dir" &
job=$!
sleep 2
expect "deadline is recorded while a child ignores SIGTERM" "$(value restic_task_exit_code)" "124"
expect "deadline keeps last-success" "$(value restic_task_last_success_timestamp_seconds)" "$success"
wait "$job" && {
  echo "FAIL a run past its deadline must exit non-zero"
  exit 1
}
echo "task-metrics: ok"
