#!/usr/bin/env bash
set -uo pipefail

source_script="$(cd "$(dirname "$0")" && pwd)/check.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
work="$(cd "$work" && pwd -P)"

scripts="$work/repo/.agents/skills/verify-change/scripts"
mkdir -p "$scripts" "$work/repo/sub" "$work/bin"
cp "$source_script" "$scripts/check.sh"
printf '#!/bin/sh\n' >"$scripts/check-untracked-files.sh"
touch "$work/repo/at-root.nix"

cat >"$work/bin/nix" <<'STUB'
#!/bin/sh
case "$*" in
*currentSystem*) echo aarch64-darwin ;;
*) pwd -P >"$STUB_OUT/structure-cwd"; exit 1 ;;
esac
STUB
cat >"$work/bin/nix-instantiate" <<'STUB'
#!/bin/sh
printf '%s\n' "$@" >"$STUB_OUT/parsed"
STUB
chmod +x "$work/bin/nix" "$work/bin/nix-instantiate" "$scripts/check.sh" "$scripts/check-untracked-files.sh"

cd "$work/repo/sub" || exit 1
STUB_OUT="$work" PATH="$work/bin:$PATH" ../.agents/skills/verify-change/scripts/check.sh --no-build >"$work/out" 2>&1

if grep -qx './at-root.nix' "$work/parsed" && [ "$(cat "$work/structure-cwd")" = "$work/repo" ]; then
  echo "ok   syntax and structure checks cover the repo root when run from a subdirectory"
else
  echo "FAIL checks did not run from the repo root"
  cat "$work/out"
  exit 1
fi

g() { git -C "$work/repo" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false "$@"; }
hint='behind origin/main'

for stub in "$scripts"/check-{unreferenced-scripts,tracing-capture,skill-frontmatter,herdr-config}.sh \
  "$work/repo/.agents/skills/credentials-manager/scripts/check-recipients.sh" \
  "$work/repo/modules/monitoring/tests/rules/scripts/run.sh" "$work/bin/python3"; do
  mkdir -p "$(dirname "$stub")"
  printf '#!/bin/sh\n' >"$stub"
  chmod +x "$stub"
done
cat >"$work/bin/nix" <<'STUB'
#!/bin/sh
case "$*" in
*currentSystem*) echo aarch64-darwin ;;
*) echo "{\"ok\":$STUB_STRUCTURE_OK,\"count\":1,\"violations\":[]}" ;;
esac
STUB

git init -q -b main "$work/repo"
g add -A
g commit -qm base
g commit -qm ahead --allow-empty
git clone -q --bare "$work/repo" "$work/origin.git"
g remote add origin "$work/origin.git"
g reset -q --hard HEAD~1

run_check() {
  STUB_STRUCTURE_OK="$1" STUB_OUT="$work" GITHUB_ACTIONS=1 PATH="$work/bin:$PATH" \
    "$scripts/check.sh" --no-build >"$work/out" 2>&1
}
expect() {
  local name="$1" want_status="$2" want_hint="$3" status=0 got_hint=no
  run_check "$4" || status=$?
  grep -q "$hint" "$work/out" && got_hint=yes
  if [ "$status" -eq "$want_status" ] && [ "$got_hint" = "$want_hint" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name (status=$status hint=$got_hint)"
    cat "$work/out"
    exit 1
  fi
}

expect "failing run behind origin/main fetches and prints the hint" 1 yes false
expect "passing run behind origin/main prints no hint" 0 no true
g merge -q --ff-only origin/main
expect "failing run containing origin/main prints no hint" 1 no false
g remote set-url origin "$work/missing.git"
g reset -q --hard HEAD~1
expect "failed fetch still counts against the last known origin/main" 1 yes false

perl -pe 's/^TIMEOUT_S = \d+$/TIMEOUT_S = 2/' "$(dirname "$source_script")/run-script-test.py" >"$scripts/run-script-test.py"
grep -qx 'TIMEOUT_S = 2' "$scripts/run-script-test.py" || {
  echo "FAIL could not shorten TIMEOUT_S"
  exit 1
}
cat >"$work/bin/python3" <<STUB
#!/bin/sh
case "\$1" in
*run-script-test.py) exec "$(command -v python3)" "\$@" ;;
esac
STUB
printf 'sleep 60\n' >"$work/repo/hang.test.sh"
printf 'true\n' >"$work/repo/quick.test.sh"
g add hang.test.sh quick.test.sh

started=$SECONDS status=0
STUB_STRUCTURE_OK=true STUB_OUT="$work" GITHUB_ACTIONS=1 PATH="$work/bin:$PATH" \
  "$scripts/check.sh" --no-build --script-tests >"$work/out" 2>&1 || status=$?
if [ "$status" -ne 0 ] && [ $((SECONDS - started)) -lt 30 ] &&
  grep -q 'hang.test.sh: timed out after 2 s' "$work/out" &&
  grep -q 'sleep 60' "$work/out" &&
  grep -q '✅ quick.test.sh' "$work/out" &&
  grep -q '1 script test(s) failed' "$work/out"; then
  echo "ok   a hung script test fails the run, naming the test, the limit and its processes"
else
  echo "FAIL hung script test not reported (status=$status)"
  cat "$work/out"
  exit 1
fi
