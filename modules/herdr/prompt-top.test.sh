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
[ -z "${NOT_READY-}" ] || { echo '{"error":{"code":"agent_not_ready"}}' >&2; exit 1; }
STUB
cat >"$tmp/bin/herdr" <<'STUB'
#!/bin/sh
echo "$*" >>"$CALLS"
case $1 in notification) exit 0 ;; esac
case "$1 $2" in "pane read") echo blocking-screen; exit 0 ;; "agent explain") echo matched-rule; exit 0 ;; esac
[ "$1 $2" != "agent prompt" ] || printf '%s' "$4" >"$CALLS.text"
[ "$1 $2" != "agent wait" ] || [ -z "${STAYS_BLOCKED-}" ] || { echo timeout >&2; exit 1; }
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
    if alive:
        os.write(fd, key.encode())
        alive = settle(2)
if alive:
    os.kill(pid, signal.SIGKILL)
os.close(fd)
status = os.waitpid(pid, 0)[1]
sys.stdout.buffer.write(screen)
sys.exit(os.waitstatus_to_exitcode(status) & 0xFF)
PY
chmod +x "$tmp/bin/"*
export PATH="$tmp/bin:$PATH" HERDR_BIN_PATH="$tmp/bin/herdr" CALLS="$tmp/calls" HOLD="$tmp/hold" XDG_STATE_HOME="$tmp/state" TERM=xterm-256color

enter=$'\r' esc=$'\x1b' intr=$'\x03'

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
  delivered && [ "$(sed -n '/^agent prompt/,$p' "$CALLS")" = "agent prompt w2:p1 $1" ]
}

run "$esc"
check "nothing is printed about unsent prompts when there are none" bash -c '! grep -qE "pgrep|Unsent" <<<"$0"' "$out"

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

run $'\e[200~one\rtwo\r\rthree\e[201~' "$enter"
check "a multi-line paste arrives whole, as one prompt" sent $'one\ntwo\n\nthree'

run a $'\e\r' b $'\n' c "$enter"
check "Alt-Enter and Ctrl-J type a newline" sent $'a\nb\nc'

for cancel in "$esc" "$intr"; do
  run 'half written' "$cancel"
  check "cancel: exits 0" [ "$status" -eq 0 ]
  check "cancel: sends nothing" [ ! -s "$CALLS" ]
done

touch "$HOLD"
run 'first' "$enter"
run 'second' "$enter"
rm "$HOLD"
check "both deliveries finish" delivered
check "deliveries take turns, because concurrent ones would claim the same agent name" bash -c '! grep -qx overlap "$0"' "$CALLS"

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

deliver() {
  : >"$CALLS"
  rm -f "$CALLS.text" "$unsent"/*
  printf '%s\n' "$1" >"$unsent/prompt.test00"
  "$tmp/bin/prompt-top.sh" --deliver "$unsent/prompt.test00"
}
for text in '--help' '-x' '--' '--wait now' '[[root]] key = "v"' "it's \\n a \\path" 'echo $HOME ${x} $(id)' 'run `date`' 'wow!! !$' $'line 1\n\nline 3' '日本語のプロンプト：テスト' $'[[hosts]]\nname = "日本"\npath = \'C:\\tmp\''; do
  deliver "$text"
  check "text reaches herdr agent prompt unchanged: $text" eval '[ "$(cat "$CALLS.text")" = "$text" ]'
done

snapshot_kept() {
  grep -qx blocking-screen "$unsent"/prompt.test00.log && grep -qx matched-rule "$unsent"/prompt.test00.log
}

NOT_READY=1 deliver 'after a slow start'
check "a top agent not ready at start is waited on, then prompted" eval '[ "$(cat "$CALLS")" = "open-top --background
pane read w2:p1 --source detection --lines 40
agent explain w2:p1
agent wait w2:p1 --until idle --timeout 300000
agent prompt w2:p1 after a slow start" ]'
check "the waited-on prompt is not kept" [ ! -e "$unsent/prompt.test00" ]
check "delivered after the wait: the blocking screen is kept" snapshot_kept

NOT_READY=1 STAYS_BLOCKED=1 deliver 'never ready'
check "a top agent that never becomes ready is not prompted" bash -c '! grep -q "^agent prompt" "$0"' "$CALLS"
check "never-ready: failure is notified" grep -q '^notification show .*did not become ready' "$CALLS"
check "never-ready: text is kept" grep -qx 'never ready' "$unsent"/prompt.test00.failed
check "never-ready: the blocking screen is kept" snapshot_kept

rm -f "$unsent"/*
HERDR_BIN_PATH= run 'idea' "$enter"
check "refuses to run without HERDR_BIN_PATH" eval '[ "$status" -ne 0 ] && delivered && [ ! -s "$CALLS" ]'

[ "$failures" -eq 0 ] && echo "all passed" || {
  echo "$failures failed"
  exit 1
}
