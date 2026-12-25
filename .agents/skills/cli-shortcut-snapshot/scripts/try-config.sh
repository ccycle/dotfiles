#!/usr/bin/env bash
set -euo pipefail

die() {
  echo "try-config: $*" >&2
  exit 1
}

usage="usage: try-config.sh <start|stop>"
command=${1:?$usage}
script_dir="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
repo_root="$(CDPATH='' cd -- "$script_dir/../../../.." && pwd)"
session="try-$(printf %s "$repo_root" | cksum | cut -d' ' -f1)"
directory="${XDG_CONFIG_HOME:?herdr keeps its sessions under it}/herdr/sessions/$session"
config="$directory/config.toml"
socket="$directory/herdr.sock"
marker="$directory/started-by-try-config"

call() {
  printf '{"id":"try","method":"%s","params":{}}\n' "$1" | nc -U -w 2 "$socket" 2>/dev/null
}

listening() {
  call ping | grep -q pong
}

stop() {
  [ -f "$marker" ] || die "refusing: $directory was not created by try-config.sh start"
  for path in "$directory" "$socket"; do
    [ ! -L "$path" ] || die "refusing to stop a server this script did not start: $path is a symlink"
  done
  if listening; then
    call server.stop >/dev/null
    for _ in $(seq 100); do
      listening || break
      sleep 0.1
    done
    ! listening || die "server still listening, directory kept: $directory"
  fi
  rm -rf "${directory:?}"
  echo "stopped $session and removed $directory"
}

start() {
  [ ! -e "$directory" ] || die "$directory exists; run '$0 stop' first"
  mkdir -p "$(dirname "$directory")"
  mkdir "$directory"
  touch "$marker"
  trap 'stop >&2' EXIT

  "$script_dir/rewrite-config.sh" |
    perl -pe 's{^\[keys\]$}{[keys]\nprefix = "ctrl+a"}' >"$config"
  printf '\n[experimental]\nallow_nested = true\n' >>"$config"
  grep -qx 'prefix = "ctrl+a"' "$config" || die "modules/herdr/config.toml has no [keys] table to put the prefix in"
  "$repo_root/.agents/skills/verify-change/scripts/check-herdr-config.sh" "$config"

  (
    trap '' HUP
    unset "${!HERDR_@}"
    HERDR_CONFIG_PATH="$config" herdr --session "$session" server </dev/null >"$directory/server.out" 2>&1 &
  )
  for _ in $(seq 100); do
    listening && break
    sleep 0.1
  done
  listening || die "server did not start: $(cat "$directory/server.out")"
  trap - EXIT

  echo "Attach (prefix is ctrl+a):"
  printf 'env -u HERDR_SOCKET_PATH -u HERDR_SESSION -u HERDR_PANE_ID -u HERDR_TAB_ID -u HERDR_WORKSPACE_ID HERDR_CONFIG_PATH=%q herdr --session %s\n' "$config" "$session"
  printf 'Stop: %q stop\n' "$0"
}

case "$command" in
start) start ;;
stop) stop ;;
*) die "$usage" ;;
esac
