#!/usr/bin/env bash
set -uo pipefail

dir="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

mkdir -p "$work/bin"
cat >"$work/bin/launchctl" <<'SH'
#!/usr/bin/env bash
if [ "$1" = print ]; then
  [ -z "${PRINT_STATUS:-}" ] || exit "$PRINT_STATUS"
  [ -n "${COMIN_PID:-}" ] || exit 113
  printf "\tpid = %s\n" "$COMIN_PID"
  exit 0
fi
echo "$*" >>"$LAUNCHCTL_LOG"
[ "$1" != bootstrap ] || [ ! -e "$BOOTSTRAP_FAILS" ]
SH
printf '#!/bin/sh\n' >"$work/bin/sleep"
chmod +x "$work/bin/launchctl" "$work/bin/sleep"
export PATH="$work/bin:$PATH" LAUNCHCTL_LOG="$work/launchctl.log" BOOTSTRAP_FAILS="$work/bootstrap-fails"

reset() {
  rm -f "$work"/marker "$work"/launchctl.log "$BOOTSTRAP_FAILS"
  echo new >"$work/new.plist"
  echo old >"$work/installed.plist"
}

expect() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

defer_in_activate_env() {
  /usr/bin/env -i PATH="$work/bin:/usr/bin:/bin:/usr/sbin:/sbin" COMIN_PID="${COMIN_PID:-}" PRINT_STATUS="${PRINT_STATUS:-}" \
    "$BASH" "$dir/defer-reload.sh" com.github.nlewo.comin "$work/new.plist" "$work/installed.plist" "$work/marker" 2>/dev/null
}
reload() { "$dir/reload.sh" com.github.nlewo.comin "$work/installed.plist" "$work/marker" 2>/dev/null; }

reset
unset COMIN_PID
defer_in_activate_env
status=$?
expect "an unloaded comin does not abort the activation" test "$status" -eq 0
expect "an unloaded comin leaves the reload to nix-darwin" test "$(cat "$work/installed.plist")" = old -a ! -e "$work/marker"

reset
PRINT_STATUS=1 defer_in_activate_env
status=$?
expect "any other launchctl failure still aborts the activation" test "$status" -ne 0

reset
/bin/sleep 30 &
export COMIN_PID=$!
defer_in_activate_env
kill "$COMIN_PID"
expect "a rebuild outside comin's process tree leaves the reload to nix-darwin" test "$(cat "$work/installed.plist")" = old -a ! -e "$work/marker"

reset
export COMIN_PID=$$
defer_in_activate_env
expect "under comin the new plist is installed before nix-darwin compares it" test "$(cat "$work/installed.plist")" = new
expect "under comin the reload is marked pending" test -e "$work/marker"

reset
echo new >"$work/installed.plist"
defer_in_activate_env
expect "an unchanged plist marks nothing" test ! -e "$work/marker"

reset
reload
expect "no pending marker means no reload" test ! -e "$LAUNCHCTL_LOG"

reset
touch "$work/marker"
reload
expect "a pending reload boots comin out, then back in from the plist" \
  test "$(cat "$LAUNCHCTL_LOG")" = "$(printf 'bootout system/com.github.nlewo.comin\nbootstrap system %s' "$work/installed.plist")"
expect "a finished reload clears the marker" test ! -e "$work/marker"

reset
touch "$work/marker" "$BOOTSTRAP_FAILS"
reload
expect "a bootstrap that keeps failing exits non-zero" test $? -ne 0
expect "a failing bootstrap is retried" test "$(grep -c bootstrap "$LAUNCHCTL_LOG")" -gt 1

exit "$failures"
