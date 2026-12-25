#!/usr/bin/env bash
set -uo pipefail

repo_root="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
if [ -z "${TRY_CONFIG_TEST_SHELL:-}" ]; then
  TRY_CONFIG_TEST_SHELL=1 exec nix shell --inputs-from "$repo_root" herdr -c bash "$0"
fi

try="$repo_root/.agents/skills/cli-shortcut-snapshot/scripts/try-config.sh"
tmp="$(mktemp -d /tmp/tc.XXXXXX)"
unset "${!HERDR_@}"
export HOME="$tmp" XDG_CONFIG_HOME="$tmp/c"
sessions="$XDG_CONFIG_HOME/herdr/sessions"
foreign="$sessions/foreign/herdr.sock"
failures=0

ping_socket() {
  printf '{"id":"p","method":"ping","params":{}}\n' | nc -U -w 2 "$1" 2>/dev/null | grep -q pong
}

check() {
  local name="$1"
  shift
  if "$@"; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    cat "$tmp/out"
    failures=$((failures + 1))
  fi
}

refuses() {
  ! "$try" "$1" >"$tmp/out" 2>&1
}

nohup herdr --session foreign server </dev/null >"$tmp/foreign.out" 2>&1 &
foreign_pid=$!
cleanup() {
  "$try" stop >/dev/null 2>&1
  kill "$foreign_pid" 2>/dev/null
  wait "$foreign_pid" 2>/dev/null
  rm -rf "${tmp:?}"
}
trap cleanup EXIT

"$try" start >"$tmp/out" 2>&1
check "start succeeds" test "$?" -eq 0
config="$(sed -n 's/.*HERDR_CONFIG_PATH=\([^ ]*\) .*/\1/p' "$tmp/out")"
directory="$(dirname "$config")"
check "prints the attach command" grep -q 'herdr --session try-' "$tmp/out"
check "server listens" ping_socket "$directory/herdr.sock"
check "bindings run the worktree's scripts" grep -qF "$repo_root/modules/herdr/order-workspaces.sh pin" "$config"
check "second start is refused" refuses start
check "second start keeps the server" ping_socket "$directory/herdr.sock"

mv "$directory/herdr.sock" "$tmp/own.sock"
ln -s "$foreign" "$directory/herdr.sock"
check "stop refuses a foreign socket" refuses stop
check "foreign server survives" ping_socket "$foreign"
rm "${directory:?}/herdr.sock"
mv "$tmp/own.sock" "$directory/herdr.sock"

"$try" stop >"$tmp/out" 2>&1
check "stop succeeds" test "$?" -eq 0
check "stop removes the directory" test ! -e "$directory"
check "stop leaves other servers" ping_socket "$foreign"

mkdir "$directory"
check "stop refuses a directory it did not create" refuses stop
check "that directory is kept" test -d "$directory"
rmdir "$directory"

exit "$((failures > 0))"
