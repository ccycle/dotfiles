#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-md-links.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

git init -q "$work/repo"
cd "$work/repo" || exit 1
scripts=.agents/skills/verify-change/scripts
mkdir -p "$scripts" docs .herdr
cp "$script" "$scripts/"
echo '.herdr/' >.gitignore
touch .herdr/handoff.md docs/tracked.md
git add .

check() {
  local name="$1" expected="$2" body="$3"
  printf '%s\n' "$body" >docs/design.md
  git add docs/design.md
  "$scripts/check-md-links.sh" >"$work/out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected, got $actual"
    cat "$work/out"
    failures=$((failures + 1))
  fi
}

check "inline code naming a gitignored file passes" 0 'See `.herdr/handoff.md`.'
check "inline code naming a tracked file fails" 1 'See `docs/tracked.md`.'
check "link to a gitignored file fails" 1 'See [handoff](../.herdr/handoff.md).'
check "link to a tracked file passes" 0 'See [tracked](tracked.md).'

[ "$failures" = 0 ]
