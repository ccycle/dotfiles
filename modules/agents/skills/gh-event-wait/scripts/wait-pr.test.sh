#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

cat >"$tmp/gh" <<'STUB'
#!/usr/bin/env bash
case "$1 $2" in
"event listen")
  case "$LISTEN" in
  unavailable)
    touch "$STUB_DIR/changed"
    echo 'HTTP 403: Event subscriptions are not enabled for this account' >&2
    exit 1
    ;;
  events)
    echo 'Listening.' >&2
    sleep 0.2
    touch "$STUB_DIR/changed"
    echo '{"type":"changed"}'
    exec sleep 30
    ;;
  dies)
    echo 'Listening.' >&2
    (sleep 5 && touch "$STUB_DIR/changed") >/dev/null 2>&1 &
    exec sleep 4
    ;;
  quiet)
    echo 'Listening.' >&2
    sleep 1
    exit 8
    ;;
  esac
  ;;
"pr view")
  [ "$STATE" != unreadable ] || exit 1
  if [ -e "$STUB_DIR/changed" ]; then echo "$STATE ${ACTIVITY_AFTER:-0}"; else echo 'OPEN 0'; fi
  ;;
"pr checks")
  if [ -e "$STUB_DIR/changed" ]; then b=$CHECKS; else b=pending; fi
  if [ "$b" = none ]; then
    echo "no checks reported on the 'x' branch" >&2
    exit 1
  fi
  printf '%s\n' $b
  ;;
esac
STUB
chmod +x "$tmp/gh"

failures=0
run() {
  local name=$1 want=$2 message=$3 rc=0
  shift 3
  rm -f "$tmp/changed"
  STUB_DIR=$tmp PATH="$tmp:$PATH" "$here/wait-pr.sh" https://github.com/o/r/pull/1 "$@" >"$tmp/out" 2>&1 || rc=$?
  if [ "$rc" = "$want" ] && grep -q "$message" "$tmp/out"; then
    echo "ok - $name"
  else
    echo "not ok - $name: exit $rc, want $want with '$message'"
    cat "$tmp/out"
    failures=1
  fi
}

export LISTEN=events STATE=OPEN CHECKS='pass skipping'
run passed 0 'checks passed' 20
CHECKS='pass fail' run failed 1 'checks failed' 20
STATE=MERGED run merged 3 'PR MERGED' 20 --until merge
STATE=CLOSED run closed 3 'PR CLOSED' 20
ACTIVITY_AFTER=1 run review 0 'new review' 20 --until review
LISTEN=quiet run timeout 8 'timed out' 1
LISTEN=unavailable run fallback 0 'gh event listen unavailable' 20
grep -q 'not enabled' "$tmp/out" || {
  echo "not ok - fallback hides gh's reason"
  failures=1
}
LISTEN=dies ACTIVITY_AFTER=1 run 'listener dies mid-wait' 0 'new review' 20 --until review --interval 5
grep -q 'gh event listen unavailable' "$tmp/out" || {
  echo "not ok - listener dies mid-wait: no polling fallback"
  failures=1
}
LISTEN=unavailable CHECKS=none run 'fallback timeout without checks' 8 'timed out' 2 --interval 1
LISTEN=unavailable STATE=unreadable run unreadable 2 'could not read' 20 --interval 1
exit "$failures"
