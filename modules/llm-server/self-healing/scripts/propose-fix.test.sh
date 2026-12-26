#!/usr/bin/env bash
set -euo pipefail

SCRIPT="$(cd "$(dirname "$0")" && pwd)/propose-fix.sh"
SANDBOX="$(mktemp -d)"
trap 'rm -rf "$SANDBOX"' EXIT
mkdir "$SANDBOX/bin"

for tool in jq date dirname; do
  ln -s "$(command -v "$tool")" "$SANDBOX/bin/$tool"
done
printf '#!/bin/sh\necho "$@" >> "%s/git.calls"\n' "$SANDBOX" >"$SANDBOX/bin/git"
printf '#!/bin/sh\necho "$@" >> "%s/opencode.calls"\n' "$SANDBOX" >"$SANDBOX/bin/opencode"
chmod +x "$SANDBOX"/bin/{git,opencode}
: >"$SANDBOX/present"

run() {
  rm -f "$SANDBOX"/*.calls
  env -i PATH="$SANDBOX/bin:/usr/bin:/bin" \
    FIX_WORKDIR="$SANDBOX/work" FIX_REPO_URL="https://forgejo.test/o/r.git" \
    FIX_REPO=o/r FIX_BASE_BRANCH=main FIX_ALLOW_LIST="modules/" FIX_MODEL=m \
    FIX_TOKEN_FILE="$1" FIX_SIGNING_KEY_FILE="$2" \
    bash "$SCRIPT" alert reason /dev/null >"$SANDBOX/out" 2>&1 || true
}

assert_aborts_before_any_work() {
  grep -q "$1" "$SANDBOX/out" || {
    echo "FAIL: expected '$1' in output:"
    cat "$SANDBOX/out"
    exit 1
  }
  if grep -qE 'fetch|clone|checkout -B|push' "$SANDBOX/git.calls" 2>/dev/null || [ -e "$SANDBOX/opencode.calls" ]; then
    echo "FAIL: work happened before the secret preflight aborted"
    cat "$SANDBOX"/*.calls
    exit 1
  fi
}

run "$SANDBOX/no-token" "$SANDBOX/present"
assert_aborts_before_any_work "no-token"

run "$SANDBOX/present" "$SANDBOX/no-key"
assert_aborts_before_any_work "no-key"

echo "propose-fix.test.sh: ok"
