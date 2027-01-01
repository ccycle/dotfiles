#!/usr/bin/env bash
set -uo pipefail

src="$(cd "$(dirname "$0")" && pwd)"
failures=0

root="$(mktemp -d)"
trap 'kill $(cat "$root"/*.pid 2>/dev/null) 2>/dev/null; rm -rf "$root"' EXIT
suite="$root/tests/cli-shortcut-snapshot"
mkdir -p "$suite/scripts" "$suite/tapes" "$root/modules/herdr" "$root/bin"
cp "$src/run.sh" "$suite/scripts/"
skill_scripts=.agents/skills/cli-shortcut-snapshot/scripts
mkdir -p "$root/$skill_scripts"
cp "$src/../../../$skill_scripts/rewrite-config.sh" "$root/$skill_scripts/"
: >"$suite/tapes/fake.tape"
echo frame >"$suite/tapes/fake.assertions"
echo frame >"$suite/tapes/fake.golden"
: >"$root/modules/herdr/config.toml"
git -C "$root" init -q
git -C "$root" -c user.name=test -c user.email=test@invalid -c commit.gpgsign=false commit --allow-empty -qm init
git -C "$root" checkout -qb "$(basename "$root")"

printf '#!/usr/bin/env bash\n' >"$root/bin/herdr"
printf '#!/usr/bin/env bash\n' >"$root/bin/find"
cat >"$root/server" <<'STUB'
trap 'sleep 1; exit' TERM
touch "$READY"
while :; do sleep 0.1; done
STUB
cat >"$root/bin/nix" <<'STUB'
#!/usr/bin/env bash
shift 3
exec "$@"
STUB
cat >"$root/bin/timeout" <<'STUB'
#!/usr/bin/env bash
export XDG_CONFIG_HOME="$FAKE_ROOT/private-xdg" READY="$FAKE_ROOT/$TAPE_RC.ready"
echo frame >"${@: -2:1}"
echo "${@: -1}" >"$FAKE_ROOT/$TAPE_RC.outer"
cd "$FAKE_ROOT"
set -m
(exec -a herdr "$BASH" server >/dev/null 2>&1) &
echo $! >"$FAKE_ROOT/$TAPE_RC.server.pid"
set +m
while [ ! -e "$READY" ]; do sleep 0.05; done
compgen -e HERDR_ >"$FAKE_ROOT/herdr-env"
[ "$TAPE_RC" != killed ] || kill -KILL 0
exit "$TAPE_RC"
STUB
chmod +x "$root/bin/"*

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
  if [ -d "$(cat "$root/$tape_rc.outer")" ]; then
    echo "FAIL tape exit $tape_rc: the outer herdr directory is left behind"
    failures=$((failures + 1))
  else
    echo "ok   tape exit $tape_rc: the outer herdr directory is removed"
  fi
done

set -m
PATH="$root/bin:$PATH" FAKE_ROOT="$root" TAPE_RC=killed \
  "$suite/scripts/run.sh" "$suite/tapes/fake.tape" >/dev/null 2>&1 &
wait $! 2>/dev/null
set +m
pid="$(cat "$root/killed.server.pid")"
for _ in $(seq 1 100); do
  kill -0 "$pid" 2>/dev/null || break
  sleep 0.1
done
if kill -0 "$pid" 2>/dev/null; then
  echo "FAIL runner process group killed: server $pid left running"
  failures=$((failures + 1))
else
  echo "ok   runner process group killed: server is stopped"
fi
rm -rf "$(cat "$root/killed.outer")"

HERDR_SOCKET_PATH=/live.sock HERDR_BIN_PATH=/live/herdr HERDR_SESSION=live HERDR_ENV=1 \
  PATH="$root/bin:$PATH" FAKE_ROOT="$root" TAPE_RC=0 \
  "$suite/scripts/run.sh" "$suite/tapes/fake.tape" >/dev/null 2>&1
leaked="$(grep -vx HERDR_CONFIG_PATH "$root/herdr-env" | tr '\n' ' ')"
if [ -z "$leaked" ]; then
  echo "ok   the caller's HERDR_* variables do not reach the test"
else
  echo "FAIL caller variables reach the test: $leaked"
  failures=$((failures + 1))
fi

printf 'missing-one\nframe\nmissing-two\n' >"$suite/tapes/fake.assertions"
for mode in "--check:not compared" "--update-golden:not written"; do
  last="$(PATH="$root/bin:$PATH" FAKE_ROOT="$root" TAPE_RC=0 \
    "$suite/scripts/run.sh" "${mode%%:*}" "$suite/tapes/fake.tape" 2>&1 >/dev/null | tail -n 1)"
  if [ "$last" = "FAIL: fake — 2 assertion(s) not found (listed above); golden ${mode#*:}" ]; then
    echo "ok   ${mode%%:*}: a failed assertion ends stderr with the summary"
  else
    echo "FAIL ${mode%%:*}: last stderr line is: $last"
    failures=$((failures + 1))
  fi
done

[ "$failures" -eq 0 ] || exit 1
echo "all passed"
