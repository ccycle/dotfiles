#!/usr/bin/env bash
set -euo pipefail

gate="$(cd "$(dirname "$0")" && pwd)/gate.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/profiles" "$tmp/store" "$tmp/textfile"

cat >"$tmp/bin/curl" <<EOF
#!/usr/bin/env bash
[ -e "$tmp/prom-down" ] && exit 7
if [[ "\$*" == *probe_success* ]] && [ -e "$tmp/probe-fail" ]; then
  echo '{"data":{"result":[{"metric":{"instance":"https://x.internal"},"value":[0,"0"]}]}}'
else
  echo '{"data":{"result":[]}}'
fi
EOF
cat >"$tmp/bin/darwin-rebuild" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$tmp/rebuild.log"
EOF
chmod +x "$tmp/bin/curl" "$tmp/bin/darwin-rebuild"
runtime_inputs=$(nix build --inputs-from "$(git -C "$(dirname "$gate")" rev-parse --show-toplevel)" \
  nixpkgs#coreutils nixpkgs#jq --no-link --print-out-paths | grep -v -- '-man$' | sed 's|$|/bin|' | paste -sd: -)
export PATH="$tmp/bin:$runtime_inputs:$PATH"

export SOAK_SECONDS=600 PROFILE="$tmp/profiles/system" STATE_DIR="$tmp/state" TEXTFILE_DIR="$tmp/textfile"
export PROM_URL=http://prom.invalid DARWIN_REBUILD="$tmp/bin/darwin-rebuild"
export ON_ROLLBACK_COMMAND="echo \"\$COMIN_HEALTH_GATE_FAILED_GENERATION->\$COMIN_HEALTH_GATE_ROLLBACK_GENERATION\" >>$tmp/hook.log"

deploy() {
  mkdir -p "$tmp/store/$1"
  ln -sfn "$tmp/store/$1" "$tmp/profiles/system-$1-link"
  ln -sfn "system-$1-link" "$tmp/profiles/system"
}
age_out() { touch -h -d "@$(($(date +%s) - 3600))" "$tmp/profiles/system-$1-link"; }
run() { HEALTH_GATE_MODE="$1" bash "$gate" >>"$tmp/gate.log"; }
metric() { grep -F "$1" "$tmp/textfile/comin_health_gate.prom" | awk '{print $2}'; }
fail() {
  echo "FAIL: $*" >&2
  cat "$tmp/gate.log" >&2
  exit 1
}
expect_status() { [ "$(metric "state=\"$1\"")" = 1 ] || fail "expected status $1"; }
rebuilds() { if [ -e "$tmp/rebuild.log" ]; then wc -l <"$tmp/rebuild.log" | xargs; else echo 0; fi; }

deploy 1
run enforce
expect_status verified
[ -n "$(metric comin_health_gate_last_run_timestamp_seconds)" ] || fail "no last-run timestamp"

deploy 2
run enforce
expect_status soaking

age_out 2
run enforce
expect_status verified
[ "$(rebuilds)" = 0 ] || fail "a healthy soak rolled back"

deploy 3
run enforce
touch "$tmp/probe-fail"
age_out 3
run enforce
expect_status failed
[ "$(cat "$tmp/rebuild.log")" = "--switch-generation 2" ] || fail "enforce did not switch to the verified generation 2"
[ "$(cat "$tmp/hook.log")" = "3->2" ] || fail "onRollbackCommand did not get the generations"
[ "$(metric 'mode="enforce"} ')" = 1 ] || fail "enforce rollback counter is not 1"

run enforce
run enforce
[ "$(rebuilds)" = 1 ] || fail "a generation that already failed was rolled back again"
expect_status failed

rm "$tmp/probe-fail"
run enforce
deploy 4
run dry-run
touch "$tmp/probe-fail"
age_out 4
run dry-run
expect_status failed
[ "$(rebuilds)" = 1 ] || fail "dry-run ran darwin-rebuild"
grep -q "dry-run: would run $tmp/bin/darwin-rebuild --switch-generation 2" "$tmp/gate.log" || fail "dry-run did not log the rollback decision"
[ "$(metric 'auto_rollback_total{mode="dry-run"}')" = 1 ] || fail "dry-run counter is not 1"
run dry-run
expect_status failed

deploy 5
run enforce
age_out 5
run enforce
expect_status verified

deploy 6
age_out 6
run enforce
expect_status verified
grep -q "first seen after its soak window ended" "$tmp/gate.log" || fail "a generation missed while paused was judged"

deploy 7
run enforce
touch "$tmp/prom-down"
age_out 7
run enforce
expect_status failed
[ "$(tail -1 "$tmp/rebuild.log")" = "--switch-generation 6" ] || fail "an unreachable Prometheus after deploy did not roll back"

HEALTH_GATE_MODE=bogus bash "$gate" 2>/dev/null && fail "an unknown mode was accepted"
echo ok
