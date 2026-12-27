record_task_metrics() {
  task=$1
  dir=$2
  start=$3
  rc=$4
  out="$dir/restic_$task.prom"
  now=$(date +%s)
  last=$(sed -n 's/^restic_task_last_success_timestamp_seconds{task="'"$task"'"} //p' "$out" 2>/dev/null || true)
  if [ "$rc" -eq 0 ]; then last=$now; fi
  {
    echo "# HELP restic_task_exit_code Exit code of the last run of the restic task."
    echo "# TYPE restic_task_exit_code gauge"
    echo "restic_task_exit_code{task=\"$task\"} $rc"
    echo "# HELP restic_task_start_timestamp_seconds Start time of the last run."
    echo "# TYPE restic_task_start_timestamp_seconds gauge"
    echo "restic_task_start_timestamp_seconds{task=\"$task\"} $start"
    echo "# HELP restic_task_end_timestamp_seconds End time of the last run."
    echo "# TYPE restic_task_end_timestamp_seconds gauge"
    echo "restic_task_end_timestamp_seconds{task=\"$task\"} $now"
    if [ -n "$last" ]; then
      echo "# HELP restic_task_last_success_timestamp_seconds End time of the last run that exited 0."
      echo "# TYPE restic_task_last_success_timestamp_seconds gauge"
      echo "restic_task_last_success_timestamp_seconds{task=\"$task\"} $last"
    fi
  } >"$out.tmp"
  mv "$out.tmp" "$out"
}

arm_deadline() {
  (
    /bin/sleep "$4"
    echo "restic-$1: still running after $4s, killing it" >&2
    record_task_metrics "$1" "$2" "$3" 124
    kill -TERM 0
  ) &
}

trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
