#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

mkdir -p "$tmp/bin"
cp "$here/prompt-top.sh" "$tmp/bin/"
cat >"$tmp/bin/open-top.sh" <<'STUB'
#!/bin/sh
echo "open-top $*" >>"$CALLS"
echo w2:p1
STUB
cat >"$tmp/bin/herdr" <<'STUB'
#!/bin/sh
echo "$*" >>"$CALLS"
[ -z "${BLOCKED-}" ] || { echo agent_blocked >&2; exit 1; }
echo '{"result":{}}'
STUB
chmod +x "$tmp/bin/"*
export PATH="$tmp/bin:$PATH" CALLS="$tmp/calls"

run() {
  : >"$CALLS"
  out=$(printf "$1" | "$tmp/bin/prompt-top.sh" 2>&1)
  status=$?
}

for input in '' '\n' '  \t \n'; do
  run "$input"
  check "'$input': exits 0" [ "$status" -eq 0 ]
  check "'$input': calls nothing" [ ! -s "$CALLS" ]
done

run 'fix the "quoted" $thing\n'
check "submit exits 0" [ "$status" -eq 0 ]
check "starts a new top agent, then submits to its pane" [ "$(cat "$CALLS")" = 'open-top --background
agent prompt w2:p1 fix the "quoted" $thing' ]

export BLOCKED=1
run 'idea\n'
check "blocked agent exits non-zero" [ "$status" -ne 0 ]
check "blocked agent is reported" grep -q agent_blocked <<<"$out"
check "failure points at prefix+shift+t" grep -q 'prefix+shift+t' <<<"$out"

[ "$failures" -eq 0 ] && echo "all passed" || {
  echo "$failures failed"
  exit 1
}
