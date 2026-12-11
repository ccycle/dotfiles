#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
export PATH="$tmp/bin:$PATH" STUB_DIR="$tmp"
failures=0

cat >"$tmp/bin/herdr" <<'EOF'
#!/usr/bin/env bash
case "$2" in
process-info)
  n=$(($(cat "$STUB_DIR/polls") + 1))
  echo "$n" >"$STUB_DIR/polls"
  state=$(sed -n "${n}p" "$STUB_DIR/states")
  [ -n "$state" ] || state=$(tail -n 1 "$STUB_DIR/states")
  case "$state" in
  gone) exit 1 ;;
  idle) fg=100 ;;
  running) fg=200 ;;
  esac
  printf '{"result":{"process_info":{"foreground_process_group_id":%s,"shell_pid":100}}}\n' "$fg"
  ;;
read) cat "$STUB_DIR/screen" ;;
*) exit 9 ;;
esac
EOF
chmod +x "$tmp/bin/herdr"

expect() {
  local name=$1 want=$2 states=$3 screen=$4
  echo 0 >"$tmp/polls"
  tr ' ' '\n' <<<"$states" >"$tmp/states"
  printf '%s' "$screen" >"$tmp/screen"
  "$here/wait-handoff.sh" p1 --line "sudo rm -rf '/x y'" --timeout 1 --interval 0 >/dev/null
  local got=$?
  if [ "$got" = "$want" ]; then echo "ok   $name"; else
    echo "FAIL $name (exit $got, want $want)"
    failures=$((failures + 1))
  fi
}

prompt=$'~/repo\n> '
pending="$prompt"$'sudo rm -rf \'/x y\''
expect "pending line never run" 2 "idle" "$pending"
expect "run then back at prompt" 0 "idle running running idle" "$pending"
expect "too fast to see running" 0 "idle" "$pending"$'\nremoved\n\n'"$prompt"
expect "older run in scrollback does not count" 2 "idle" "$pending"$'\n\n'"$pending"
expect "still running at timeout" 3 "running" "$pending"
expect "tab closed" 4 "idle gone" "$pending"

"$here/wait-handoff.sh" p1 --timeout 1 >/dev/null 2>&1
if [ $? = 1 ]; then echo "ok   missing --line is a usage error"; else
  echo "FAIL missing --line is a usage error"
  failures=$((failures + 1))
fi

exit "$failures"
