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
sleep 1
echo "open-top $*" >>"$CALLS"
echo w2:p1
STUB
cat >"$tmp/bin/herdr" <<'STUB'
#!/bin/sh
echo "$*" >>"$CALLS"
case $1 in notification) exit 0 ;; esac
[ -z "${BLOCKED-}" ] || { echo agent_blocked >&2; exit 1; }
echo '{"result":{}}'
STUB
chmod +x "$tmp/bin/"*
runtime_inputs=$(nix build --inputs-from "$(git -C "$here" rev-parse --show-toplevel)" \
  nixpkgs#bashInteractive --no-link --print-out-paths | grep -v -- '-man$' | sed 's|$|/bin|' | paste -sd: -)
export PATH="$tmp/bin:$runtime_inputs:$PATH" CALLS="$tmp/calls" XDG_STATE_HOME="$tmp/state"
unsent="$tmp/state/herdr/prompt-top-unsent"
delivered() {
  for _ in {1..100}; do
    compgen -G "$unsent/prompt.??????" >/dev/null || return 0
    sleep 0.1
  done
  return 1
}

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

run_tty() {
  : >"$CALLS"
  python3 - "$tmp/bin/prompt-top.sh" "$@" <<'PY'
import os, pty, select, sys, time

pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], sys.argv[1:2])

def wait(seconds):
    end = time.time() + seconds
    while time.time() < end:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done:
            sys.exit(os.waitstatus_to_exitcode(status))
        if select.select([fd], [], [], 0.05)[0]:
            try:
                os.read(fd, 1000)
            except OSError:
                time.sleep(0.05)

wait(1)
for keys in sys.argv[2:]:
    os.write(fd, keys.encode())
    wait(0.5)
wait(5)
os.kill(pid, 9)
sys.exit("prompt-top.sh did not exit")
PY
  status=$?
}

run_tty $'\e'
check "Esc on empty prompt: exits 0" [ "$status" -eq 0 ]
check "Esc on empty prompt: calls nothing" [ ! -s "$CALLS" ]
run_tty idea $'\e[D' $'\e'
check "Esc mid-text: exits 0" [ "$status" -eq 0 ]
check "Esc mid-text: calls nothing" [ ! -s "$CALLS" ]
run_tty ac $'\e[D' b $'\r'
check "popup on a pty exits 0" [ "$status" -eq 0 ]
check "popup closes before delivery" [ ! -s "$CALLS" ]
check "delivery survives the popup's hangup" delivered
check "arrow keys still edit" grep -qx 'agent prompt w2:p1 abc' "$CALLS"

run 'fix the "quoted" $thing\n'
check "submit exits 0" [ "$status" -eq 0 ]
check "delivery finishes" delivered
check "starts a new top agent, then submits to its pane" [ "$(cat "$CALLS")" = 'open-top --background
agent prompt w2:p1 fix the "quoted" $thing' ]
check "delivered text is not kept" [ -z "$(compgen -G "$unsent/prompt.*")" ]

export BLOCKED=1
run 'idea\n'
check "submit to a blocked agent still closes" [ "$status" -eq 0 ]
check "failed delivery finishes" delivered
sleep 0.5
check "failure is notified" grep -q '^notification show .*agent_blocked' "$CALLS"
check "failed text is kept" grep -qx idea "$unsent"/prompt.*.failed
run ''
check "next popup points at the kept text" grep -qF "$unsent" <<<"$out"

[ "$failures" -eq 0 ] && echo "all passed" || {
  echo "$failures failed"
  exit 1
}
