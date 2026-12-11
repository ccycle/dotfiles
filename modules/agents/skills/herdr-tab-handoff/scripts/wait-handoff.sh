#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: wait-handoff.sh <pane-id> --line <typed-text> --timeout <seconds> [--interval <seconds>]

Watch a Herdr pane where a command was typed (not submitted) for the user,
and return once the user has run it and the shell is back at its prompt.
Never sends input to the pane.

The command counts as started when the pane's foreground process group is
not the shell, and as finished when the shell is in the foreground again,
either after a started state was seen or with output below the last line
containing <typed-text> (a command too fast to be seen running).

Exit status:
  0  the command ran and the shell is back at its prompt
  1  usage error
  2  --timeout expired and the command was never started
  3  --timeout expired while the command is still running
  4  the pane is gone (the user closed the tab)

--interval defaults to 1 second.
EOF
}

die() {
  printf 'wait-handoff: %s\n' "$*" >&2
  exit 1
}

pane='' line='' timeout='' interval=1 nargs=0
while [ $# -gt 0 ]; do
  case "$1" in
  --line)
    line=${2:?--line needs a value}
    shift 2
    ;;
  --timeout)
    timeout=${2:?--timeout needs a value}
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
  -*)
    usage >&2
    die "unknown option: $1"
    ;;
  *)
    case $((nargs++)) in
    0) pane=$1 ;;
    *) die "unexpected argument: $1" ;;
    esac
    shift
    ;;
  esac
done
[ -n "$pane" ] || die "<pane-id> is required"
[ -n "$line" ] || die "--line is required"
[[ $timeout =~ ^[0-9]+$ ]] || die "--timeout must be a number of seconds"
[[ $interval =~ ^[0-9]+$ ]] || die "--interval must be a number of seconds"

foreground_is_shell() {
  jq -e '.result.process_info | .foreground_process_group_id == .shell_pid' <<<"$1" >/dev/null
}

output_below_typed_line() {
  herdr pane read "$pane" --source recent-unwrapped --lines 200 |
    TYPED="$line" awk '
      index($0, ENVIRON["TYPED"]) { seen = 1; below = 0; next }
      seen && NF { below = 1 }
      END { exit !below }'
}

deadline=$((SECONDS + timeout)) started=0
while :; do
  info=$(herdr pane process-info --pane "$pane" 2>/dev/null) || {
    echo "Pane $pane is gone."
    exit 4
  }
  if ! foreground_is_shell "$info"; then
    [ "$started" = 1 ] || echo "Started in pane $pane."
    started=1
  elif [ "$started" = 1 ] || output_below_typed_line; then
    echo "Finished in pane $pane; the shell is back at its prompt."
    exit 0
  fi
  if [ "$SECONDS" -ge "$deadline" ]; then
    if [ "$started" = 1 ]; then
      echo "Still running in pane $pane after ${timeout}s."
      exit 3
    fi
    echo "Not started in pane $pane after ${timeout}s."
    exit 2
  fi
  sleep "$interval"
done
