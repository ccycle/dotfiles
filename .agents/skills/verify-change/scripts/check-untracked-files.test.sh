#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-untracked-files.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

git init -q "$work/repo"
cd "$work/repo" || exit 1
git -c user.name=t -c user.email=t@t commit -q --allow-empty -m init

check() {
  local name="$1" expected="$2"
  "$script" >"$work/out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected, got $actual"
    cat "$work/out"
    failures=$((failures + 1))
  fi
}

check "clean tree passes" 0

skill=modules/agents/skills/new-skill
mkdir -p "$skill"
printf -- '---\nname: new-skill\n---\n' >"$skill/SKILL.md"
check "new skill directory left untracked fails" 1
grep -q "$skill/SKILL.md" "$work/out" || {
  echo "FAIL error does not name the file"
  failures=$((failures + 1))
}
grep -q 'git add -N' "$work/out" || {
  echo "FAIL error does not name the fix"
  failures=$((failures + 1))
}

git add -N "$skill/SKILL.md"
check "new skill directory after git add -N passes" 0

printf 'ignored\n' >.gitignore
git add .gitignore
printf 'x\n' >ignored
check "gitignored file passes" 0

[ "$failures" -eq 0 ]
