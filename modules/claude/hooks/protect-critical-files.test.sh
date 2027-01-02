#!/usr/bin/env bash
set -euo pipefail

hook="$("$(dirname "$0")/build-bins.sh")/protect-critical-files"
failures=0

decision() {
  local tool=$1 path=$2
  jq -nc --arg t "$tool" --arg p "$path" '{tool_name:$t,tool_input:{file_path:$p}}' |
    "$hook" | jq -rs '.[0].hookSpecificOutput.permissionDecision // "none"'
}

expect() {
  local want=$1 tool=$2 path=$3 got
  got=$(decision "$tool" "$path")
  if [ "$got" = "$want" ]; then
    printf 'ok   %-4s %-5s %s\n' "$got" "$tool" "$path"
  else
    printf 'FAIL want %s, got %s for %s %s\n' "$want" "$got" "$tool" "$path"
    failures=$((failures + 1))
  fi
}

for tool in Edit Write; do
  expect deny "$tool" "flake.lock"
  expect deny "$tool" "/repo/flake.lock"
  expect deny "$tool" "modules/attic/secrets.yaml"
  expect deny "$tool" "modules/immich/secrets-mac-mini-m4-pro.yaml"
  expect deny "$tool" "modules/foo/secrets.yml"
  expect deny "$tool" "modules/foo/secrets-host.yml"
  expect deny "$tool" "modules/foo/secrets.json"
  expect deny "$tool" "modules/foo/secrets-prod.json"

  expect none "$tool" "flake.nix"
  expect none "$tool" "modules/attic/secrets.nix"
  expect none "$tool" "modules/claude/home.nix"
  expect none "$tool" "modules/foo/my-secrets.yaml"
  expect none "$tool" "README.md"
done

expect none Read "modules/attic/secrets.yaml"
expect none Read "flake.lock"

event_name=$(
  jq -nc '{tool_name:"Edit",tool_input:{file_path:"modules/immich/secrets-mac-mini-m4-pro.yaml"}}' |
    "$hook" | jq -r '.hookSpecificOutput.hookEventName'
)
if [ "$event_name" = "PreToolUse" ]; then
  echo "ok   hookEventName is PreToolUse"
else
  echo "FAIL expected hookEventName PreToolUse, got $event_name"
  failures=$((failures + 1))
fi

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
