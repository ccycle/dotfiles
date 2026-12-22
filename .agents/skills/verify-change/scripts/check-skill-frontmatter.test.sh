#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-skill-frontmatter.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

git init -q "$work/repo"
cd "$work/repo" || exit 1
mkdir -p .agents/skills/good modules/agents/skills/bad
cat >.agents/skills/good/SKILL.md <<'MD'
---
name: good
description: "Quoted: a colon is fine here."
---
# Good
MD
git add -A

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

check "quoted description passes" 0

cat >modules/agents/skills/bad/SKILL.md <<'MD'
---
name: bad
description: Triage PRs: rebase and merge.
---
MD
git add -A
check "unquoted description with ': ' fails" 1
grep -q 'modules/agents/skills/bad/SKILL.md' "$work/out" || {
  echo "FAIL error does not name the file"
  failures=$((failures + 1))
}
grep -q 'wrap it in double quotes' "$work/out" || {
  echo "FAIL error does not name the fix"
  failures=$((failures + 1))
}

printf '# no frontmatter\n' >modules/agents/skills/bad/SKILL.md
check "missing frontmatter fails" 1

printf -- '---\nname: bad\ndescription: "%s"\n---\n' "$(printf '壁%.0s' $(seq 1024))" >modules/agents/skills/bad/SKILL.md
check "1024-character multibyte description passes" 0
printf -- '---\nname: bad\ndescription: "%s"\n---\n' "$(printf 'x%.0s' $(seq 1025))" >modules/agents/skills/bad/SKILL.md
check "1025-character description fails" 1

[ "$failures" -eq 0 ]
