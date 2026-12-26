#!/usr/bin/env bash
set -uo pipefail

src="$(cd "$(dirname "$0")" && pwd)"
failures=0

root="$(mktemp -d)"
trap 'kill $(cat "$root"/*.pid 2>/dev/null) 2>/dev/null; pkill -f -- "$root/chrome"; rm -rf "$root"' EXIT
suite="$root/tests/cli-shortcut-snapshot"
mkdir -p "$suite/scripts" "$suite/tapes" "$root/modules/herdr" "$root/bin"
cp "$src/run.sh" "$suite/scripts/"
skill_scripts=.agents/skills/cli-shortcut-snapshot/scripts
mkdir -p "$root/$skill_scripts"
cp "$src/../../../$skill_scripts/rewrite-config.sh" "$root/$skill_scripts/"
: >"$suite/tapes/fake.tape"
: >"$root/modules/herdr/config.toml"
git -C "$root" init -q
git -C "$root" -c user.name=test -c user.email=test@invalid -c commit.gpgsign=false commit --allow-empty -qm init

printf '#!/usr/bin/env bash\n' >"$root/bin/herdr"
printf '#!/usr/bin/env bash\n' >"$root/bin/find"
cat >"$root/server" <<'STUB'
trap 'sleep 1; exit' TERM
touch "$READY"
while :; do sleep 0.1; done
STUB
cat >"$root/chrome" <<'STUB'
while :; do sleep 0.1; done
STUB
cat >"$root/bin/nix" <<'STUB'
#!/usr/bin/env bash
shift 3
export TMPDIR="$FAKE_ROOT/nix-shell.$TAPE_RC"
exec "$@"
STUB
cat >"$root/bin/timeout" <<'STUB'
#!/usr/bin/env bash
export XDG_CONFIG_HOME="$FAKE_ROOT/private-xdg" READY="$FAKE_ROOT/$TAPE_RC.ready"
cd "$FAKE_ROOT"
set -m
(exec -a herdr "$BASH" server >/dev/null 2>&1) &
echo $! >"$FAKE_ROOT/$TAPE_RC.server.pid"
"$BASH" "$FAKE_ROOT/chrome" "--user-data-dir=$TMPDIR/rod/user-data/1" >/dev/null 2>&1 &
echo $! >"$FAKE_ROOT/$TAPE_RC.chrome.pid"
set +m
while [ ! -e "$READY" ]; do sleep 0.05; done
compgen -e HERDR_ >"$FAKE_ROOT/herdr-env"
[ "$TAPE_RC" != killed ] || kill -KILL 0
exit "$TAPE_RC"
STUB
chmod +x "$root/bin/"*

set -m
"$BASH" "$root/chrome" "--user-data-dir=$root/nix-shell.other/rod/user-data/1" >/dev/null 2>&1 &
echo $! >"$root/other-run.chrome.pid"
set +m

for tape_rc in 0 1; do
  PATH="$root/bin:$PATH" FAKE_ROOT="$root" TAPE_RC="$tape_rc" \
    "$suite/scripts/run.sh" "$suite/tapes/fake.tape" >/dev/null 2>&1
  rc=$?
  pid="$(cat "$root/$tape_rc.server.pid")"
  if [ "$rc" -eq "$tape_rc" ] && ! kill -0 "$pid" 2>/dev/null; then
    echo "ok   tape exit $tape_rc: server under a private config home is stopped"
  else
    echo "FAIL tape exit $tape_rc: runner exit $rc, server $pid left running or status lost"
    failures=$((failures + 1))
  fi
  chrome="$(cat "$root/$tape_rc.chrome.pid")"
  if kill -0 "$chrome" 2>/dev/null; then
    echo "FAIL tape exit $tape_rc: Chrome $chrome under the run's nix TMPDIR left running"
    failures=$((failures + 1))
  else
    echo "ok   tape exit $tape_rc: Chrome under the run's nix TMPDIR is stopped"
  fi
done

set -m
PATH="$root/bin:$PATH" FAKE_ROOT="$root" TAPE_RC=killed \
  "$suite/scripts/run.sh" "$suite/tapes/fake.tape" >/dev/null 2>&1 &
wait $! 2>/dev/null
set +m
for what in server chrome; do
  pid="$(cat "$root/killed.$what.pid")"
  for _ in $(seq 1 100); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.1
  done
  if kill -0 "$pid" 2>/dev/null; then
    echo "FAIL runner process group killed: $what $pid left running"
    failures=$((failures + 1))
  else
    echo "ok   runner process group killed: $what is stopped"
  fi
done

if kill -0 "$(cat "$root/other-run.chrome.pid")" 2>/dev/null; then
  echo "ok   Chrome under another run's nix TMPDIR survives every cleanup"
else
  echo "FAIL the cleanup killed a Chrome under another run's nix TMPDIR"
  failures=$((failures + 1))
fi

HERDR_SOCKET_PATH=/live.sock HERDR_BIN_PATH=/live/herdr HERDR_SESSION=live HERDR_ENV=1 \
  PATH="$root/bin:$PATH" FAKE_ROOT="$root" TAPE_RC=0 \
  "$suite/scripts/run.sh" "$suite/tapes/fake.tape" >/dev/null 2>&1
leaked="$(grep -vx HERDR_CONFIG_PATH "$root/herdr-env" | tr '\n' ' ')"
if [ -z "$leaked" ]; then
  echo "ok   the caller's HERDR_* variables do not reach the recording"
else
  echo "FAIL caller variables reach the recording: $leaked"
  failures=$((failures + 1))
fi

[ "$failures" -eq 0 ] || exit 1
echo "all passed"
