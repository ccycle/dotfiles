#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../../.." && pwd)"
script="$here/check-agent-hook-parity.py"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

for f in modules/claude/settings.json modules/claude/hooks/src/bin/agent-pre-tool-use.rs modules/antigravity-cli/hooks.json modules/pi/herdr-guards.ts modules/opencode/herdr-guards.js; do
  mkdir -p "$work/$(dirname "$f")"
  cp "$repo/$f" "$work/$f"
done

check() {
  local name="$1" expected="$2" pattern="$3"
  python3 "$script" "$work" >"$work/out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ] && grep -q -- "$pattern" "$work/out"; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected with '$pattern', got $actual"
    cat "$work/out"
    failures=$((failures + 1))
  fi
}

check "repository state passes" 0 "Claude-only with a reason"

settings="$work/modules/claude/settings.json"
cp "$settings" "$work/settings.orig"
jq '.hooks.PreToolUse += [{"matcher":"Bash","hooks":[{"type":"command","command":"@claudeHooks@/bin/new-guard"}]}]' "$work/settings.orig" >"$settings"
check "unwired Claude-only hook fails and names the fix" 1 "new-guard is wired .* Add it to GUARDS"

perl -pi -e 's/^(const GUARDS: \[&str; )(\d+)(\] = \[)/$1 . ($2 + 1) . $3 . q("new-guard", )/e' "$work/modules/claude/hooks/src/bin/agent-pre-tool-use.rs"
check "hook run by the adapter passes" 0 "shared"

cp "$work/settings.orig" "$settings"
check "adapter guard not wired for Claude still passes" 0 "shared"

jq 'del(.hooks.PostToolUse)' "$work/settings.orig" >"$settings"
check "stale exception fails" 1 "lists register-new-pr, which is not wired"

exit "$failures"
