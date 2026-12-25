#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
export PATH="$tmp/bin:$PATH" STUB_DIR="$tmp"
failures=0

cat >"$tmp/bin/herdr" <<'STUB'
#!/usr/bin/env bash
case "$2" in
process-info)
  [ ! -e "$STUB_DIR/gone" ] || exit 1
  echo '{"result":{"process_info":{"shell_pid":100}}}'
  ;;
close) echo "$3" >"$STUB_DIR/closed" ;;
*) exit 9 ;;
esac
STUB
cat >"$tmp/bin/ps" <<'STUB'
#!/usr/bin/env bash
case "$1" in
-o) echo "ttys001 " ;;
-t) cat "$STUB_DIR/procs" ;;
esac
STUB
chmod +x "$tmp/bin/herdr" "$tmp/bin/ps"

idle='  100   100 -zsh
  101   101 -zsh
  102   101 /nix/store/x/gitstatusd -G v1'

expect() {
  local name=$1 want=$2 closed=$3 procs=$4
  rm -f "$tmp/closed"
  printf '%s\n' "$procs" >"$tmp/procs"
  "$here/close-handoff.sh" p1 t1 --timeout 0 >/dev/null
  local got=$?
  if [ "$got" = "$want" ] && [ "$(cat "$tmp/closed" 2>/dev/null)" = "$closed" ]; then echo "ok   $name"; else
    echo "FAIL $name (exit $got, want $want)"
    failures=$((failures + 1))
  fi
}

expect "idle shell with prompt helpers" 0 t1 "$idle"
expect "detached job keeps the tab" 3 "" "$idle"$'\n  200   199 lockf -k lock ./deliver'
expect "foreground command keeps the tab" 3 "" "$idle"$'\n  300   300 sleep 9'
touch "$tmp/gone"
expect "pane already gone" 0 "" "$idle"

"$here/close-handoff.sh" p1 t1 >/dev/null 2>&1
if [ $? = 1 ]; then echo "ok   missing --timeout is a usage error"; else
  echo "FAIL missing --timeout is a usage error"
  failures=$((failures + 1))
fi

exit "$failures"
