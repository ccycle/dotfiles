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
cp "$src/../../../$skill_scripts/worktree-config.sh" "$root/$skill_scripts/"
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
cat >"$root/bin/nix" <<'STUB'
#!/usr/bin/env bash
export XDG_CONFIG_HOME="$FAKE_ROOT/private-xdg" READY="$FAKE_ROOT/$TAPE_RC.ready"
cd "$FAKE_ROOT"
(exec -a herdr "$BASH" server >/dev/null 2>&1) &
echo $! >"$FAKE_ROOT/$TAPE_RC.pid"
while [ ! -e "$READY" ]; do sleep 0.05; done
exit "$TAPE_RC"
STUB
chmod +x "$root/bin/"*

for tape_rc in 0 1; do
  PATH="$root/bin:$PATH" FAKE_ROOT="$root" TAPE_RC="$tape_rc" \
    "$suite/scripts/run.sh" "$suite/tapes/fake.tape" >/dev/null 2>&1
  rc=$?
  pid="$(cat "$root/$tape_rc.pid")"
  if [ "$rc" -eq "$tape_rc" ] && ! kill -0 "$pid" 2>/dev/null; then
    echo "ok   tape exit $tape_rc: server under a private config home is stopped"
  else
    echo "FAIL tape exit $tape_rc: runner exit $rc, server $pid left running or status lost"
    failures=$((failures + 1))
  fi
done

[ "$failures" -eq 0 ] || exit 1
echo "all passed"
