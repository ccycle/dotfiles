#!/usr/bin/env bash
set -uo pipefail

gate="$(cd "$(dirname "$0")" && pwd)/review-gate.sh"
repo="$(mktemp -d)"
trap 'rm -rf "$repo"' EXIT
failures=0

g() { git -C "$repo" -c user.name=test -c user.email=test@invalid -c commit.gpgsign=false "$@"; }
put() { mkdir -p "$repo/$(dirname "$1")" && echo "${2:-x}" >"$repo/$1"; }

g init -q -b main
for f in tests/cli-shortcut-snapshot/tapes/demo.golden tests/cli-shortcut-snapshot/tapes/demo.assertions \
  modules/immich/tests/e2e/specs/login.spec.ts modules/immich/tests/e2e/fixtures/user.json \
  modules/herdr/prompt-top.test.sh modules/herdr/prompt-top.sh .agents/skills/triage-prs/scripts/triage.sh; do
  put "$f"
done
g add -A && g commit -qm base

expect() {
  local want=$1 name=$2 got
  shift 2
  g checkout -q -B case main
  "$@"
  g add -A && g commit -qm case --allow-empty
  got="$(cd "$repo" && bash "$gate" main case 2>/dev/null)"
  if [ "$got" = "$want" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: want $want, got $got"
    failures=$((failures + 1))
  fi
}

expect auto "code change" put modules/herdr/prompt-top.sh changed
expect auto "new test script" put modules/herdr/new.test.sh
expect auto "new golden and assertions" eval 'put tests/cli-shortcut-snapshot/tapes/new.golden; put tests/cli-shortcut-snapshot/tapes/new.assertions'
expect auto "new e2e spec" put modules/immich/tests/e2e/specs/new.spec.ts
expect auto "empty change set" true

expect needs-human "modified TUI golden" put tests/cli-shortcut-snapshot/tapes/demo.golden changed
expect needs-human "modified assertions" put tests/cli-shortcut-snapshot/tapes/demo.assertions changed
expect needs-human "modified e2e spec" put modules/immich/tests/e2e/specs/login.spec.ts changed
expect needs-human "modified e2e fixture" put modules/immich/tests/e2e/fixtures/user.json changed
expect needs-human "modified existing test script" put modules/herdr/prompt-top.test.sh changed
expect needs-human "deleted existing test script" g rm -q modules/herdr/prompt-top.test.sh
expect needs-human "renamed golden counts as a deletion" g mv tests/cli-shortcut-snapshot/tapes/demo.golden tests/cli-shortcut-snapshot/tapes/moved.golden
expect needs-human "one expectation change taints the PR" eval 'put modules/herdr/prompt-top.sh changed; put modules/herdr/prompt-top.test.sh changed'
expect needs-human "changes the gate itself" put .agents/skills/triage-prs/scripts/triage.sh changed
expect needs-human "git-quoted path" put $'modules/herdr/new\nline.sh'

bash "$gate" >/dev/null 2>&1
rc=$?
if [ "$rc" -eq 2 ]; then echo "ok   rejects missing arguments"; else
  echo "FAIL rejects missing arguments: exit $rc"
  failures=$((failures + 1))
fi

[ "$failures" -eq 0 ] || exit 1
echo "all passed"
