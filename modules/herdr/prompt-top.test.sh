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
mkdir "$CALLS.busy" 2>/dev/null || echo overlap >>"$CALLS"
sleep 1
while [ -e "$HOLD" ]; do sleep 0.1; done
echo "open-top $*" >>"$CALLS"
rmdir "$CALLS.busy" 2>/dev/null
echo w2:p1
STUB
cat >"$tmp/bin/herdr" <<'STUB'
#!/bin/sh
echo "$*" >>"$CALLS"
case $1 in notification) exit 0 ;; esac
[ -z "${BLOCKED-}" ] || { echo agent_blocked >&2; exit 1; }
echo '{"result":{}}'
STUB
cat >"$tmp/drive.py" <<'PY'
import fcntl, os, pty, select, signal, struct, sys, termios, time

pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], sys.argv[1:2])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 12, 200, 0, 0))

screen = b""


def settle(first):
    global screen
    wait = first
    while select.select([fd], [], [], wait)[0]:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            return False
        if not chunk:
            return False
        screen += chunk
        if b"\x1b[6n" in chunk:
            os.write(fd, b"\x1b[1;1R")
        wait = 0.5
    return True


alive = settle(10)
for key in sys.argv[2:]:
    if key == "HANGUP":
        os.kill(pid, signal.SIGHUP)
        break
    if alive:
        os.write(fd, key.encode())
        alive = settle(2)
if alive and "HANGUP" not in sys.argv:
    os.kill(pid, signal.SIGKILL)
os.close(fd)
status = os.waitpid(pid, 0)[1]
sys.stdout.buffer.write(screen)
sys.exit(os.waitstatus_to_exitcode(status) & 0xFF)
PY
chmod +x "$tmp/bin/"*
command -v fzf >/dev/null || PATH="$(nix build --inputs-from "$here" nixpkgs#fzf --no-link --print-out-paths | grep -v -- '-man$')/bin:$PATH"
export PATH="$tmp/bin:$PATH" CALLS="$tmp/calls" HOLD="$tmp/hold" XDG_STATE_HOME="$tmp/state" TERM=xterm-256color
drafts="$tmp/state/herdr/prompt-top-drafts"

enter=$'\r' new=$'\x0e' next=$'\t' esc=$'\x1b' intr=$'\x03' clear=$'\x15'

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
  out=$(python3 "$tmp/drive.py" "$tmp/bin/prompt-top.sh" "$@")
  status=$?
}
sent() {
  delivered && [ "$(grep '^agent prompt' "$CALLS")" = "agent prompt w2:p1 $1" ]
}
saved() { [ "$(cat "$drafts")" = "$(printf '%s\n' "$@")" ]; }

for input in '' '  '; do
  run "$input" "$enter"
  check "'$input': exits 0" [ "$status" -eq 0 ]
  check "'$input': calls nothing" [ ! -s "$CALLS" ]
done

run 'fix the "quoted" $thing' "$enter"
check "submit exits 0" [ "$status" -eq 0 ]
check "popup closes before delivery, because waiting for an agent to start would hold up the work it was meant not to interrupt" [ ! -s "$CALLS" ]
check "delivery survives the popup's hangup, because herdr kills a popup's plain background jobs" delivered
check "starts a new top agent, then submits to its pane" [ "$(cat "$CALLS")" = 'open-top --background
agent prompt w2:p1 fix the "quoted" $thing' ]
check "delivered text is not kept" [ -z "$(compgen -G "$unsent/prompt.*")" ]

run ac $'\e[D' b "$enter"
check "arrow keys edit the line" sent abc

run 'first idea' "$new" 'second idea' "$enter"
check "set aside, then the current draft is sent" sent 'second idea'
run "$enter"
check "the other draft is shown next time and sent" sent 'first idea'

run 'one more' "$new" 'and another' "$enter"
check "Enter with drafts left sends one and keeps the popup open" [ "$status" -ne 0 ]
check "only the front draft is sent" sent 'and another'
run "$enter"
check "Enter on the last draft closes the popup" [ "$status" -eq 0 ]
check "the last draft is sent" sent 'one more'
run 'a1' "$new" 'b2' "$enter" "$enter"
check "each Enter sends the next draft in order" [ "$(delivered && grep '^agent prompt' "$CALLS")" = 'agent prompt w2:p1 b2
agent prompt w2:p1 a1' ]
check "deliveries take turns, because concurrent ones would claim the same agent name" bash -c '! grep -qx overlap "$0"' "$CALLS"

run 'alpha' "$new" 'beta' "$next" ' more' "$enter"
check "Tab switches drafts and edits stick" sent 'alpha more'
run "$enter"
check "the draft switched away from is kept" sent 'beta'

for cancel in "$esc" "$intr" HANGUP; do
  rm -f "$drafts"
  run 'kept one' "$new" 'half written' "$cancel"
  check "cancel: sends nothing" [ ! -s "$CALLS" ]
  check "cancel: both drafts are saved" saved 'half written' 'kept one'
  run "$enter"
  check "reopen: the current draft reappears" sent 'half written'
  run "$enter"
  check "reopen: the set-aside draft reappears" sent 'kept one'
done

rm -f "$drafts"
run 'kept' "$new" "$esc"
run "$enter"
check "a set-aside draft is shown after an empty input was cancelled" sent 'kept'

run 'discard me' "$clear" "$esc"
run "$enter"
check "a cleared draft is gone" [ ! -s "$CALLS" ]

rm -f "$drafts"
run 'one' "$new" 'two' "$new" 'three' "$new" 'four' "$new" 'five' "$esc"
run "$esc"
check "set-aside drafts are drawn as stacked cards" grep -q '┌─ one ' <<<"$out"
check "cards beyond three are counted" grep -q '(+1) three' <<<"$out"
rm -f "$drafts"

export BLOCKED=1
run 'idea' "$enter"
check "submit to a blocked agent still closes" [ "$status" -eq 0 ]
check "failed delivery finishes" delivered
sleep 0.5
check "failure is notified, because nobody watches a background delivery" grep -q '^notification show .*agent_blocked' "$CALLS"
check "failed text is kept" grep -qx idea "$unsent"/prompt.*.failed
run "$esc"
check "next popup points at the kept text" grep -qF "$unsent" <<<"$out"

rm "$unsent"/*
unset BLOCKED
touch "$HOLD"
run 'running' "$enter"
run 'queued' "$enter"
run "$esc"
check "running and queued deliveries are not reported" [ "$(grep -cF "$unsent" <<<"$out")" -eq 0 ]
pkill -9 -f -- "--deliver $unsent"
rm "$HOLD"
run "$esc"
check "a killed delivery is reported" grep -qF "$unsent" <<<"$out"

[ "$failures" -eq 0 ] && echo "all passed" || {
  echo "$failures failed"
  exit 1
}
