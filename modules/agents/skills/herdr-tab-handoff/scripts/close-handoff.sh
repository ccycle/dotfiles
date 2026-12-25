#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage: close-handoff.sh <pane-id> <tab-id> --timeout <seconds>

Close a handoff tab once nothing the typed command started is left on the
pane's terminal. Closing the tab kills those processes, including background
jobs that ignore SIGHUP.

A process counts as left over when its process group holds no copy of the
shell itself (prompt helpers are forks of the shell). A background subshell
or function started by the interactive shell is therefore not detected.

Exit status:
  0  the tab is closed (or the pane was already gone)
  1  usage error
  3  --timeout expired with processes still running; the tab is left open
USAGE
}

die() {
  usage >&2
  printf 'close-handoff: %s\n' "$*" >&2
  exit 1
}

[ "${1:-}" != --help ] || {
  usage
  exit 0
}
[ $# = 4 ] && [ "$3" = --timeout ] && [[ $4 =~ ^[0-9]+$ ]] ||
  die "expected <pane-id> <tab-id> --timeout <seconds>"
pane=$1 tab=$2 timeout=$4

leftovers() {
  ps -t "$1" -o pid=,pgid=,command= |
    awk -v shell="$2" '
      { pid = $1; group[pid] = $2; line[pid] = $0; sub(/^ *[0-9]+ +[0-9]+ +/, ""); cmd[pid] = $0 }
      END {
        for (p in cmd) if (cmd[p] == cmd[shell]) helper[group[p]] = 1
        for (p in cmd) if (!(group[p] in helper)) print line[p]
      }'
}

deadline=$((SECONDS + timeout))
while :; do
  info=$(herdr pane process-info --pane "$pane" 2>/dev/null) || {
    echo "Pane $pane is already gone."
    exit 0
  }
  shell=$(jq -er .result.process_info.shell_pid <<<"$info")
  tty=$(ps -o tty= -p "$shell" | tr -d ' ')
  left=$(leftovers "$tty" "$shell")
  [ -n "$left" ] || break
  if [ "$SECONDS" -ge "$deadline" ]; then
    printf 'Tab %s left open; still running after %ss:\n%s\n' "$tab" "$timeout" "$left"
    exit 3
  fi
  sleep 1
done
herdr tab close "$tab" >/dev/null
echo "Closed tab $tab."
