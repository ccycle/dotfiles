#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-unreferenced-scripts.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

git init -q "$work/repo"
cd "$work/repo" || exit 1
skill=.agents/skills/demo
mkdir -p "$skill/scripts"
printf '#!/usr/bin/env bash\necho hi\n' >"$skill/scripts/tool.sh"
printf '#!/usr/bin/env bash\necho test\n' >"$skill/scripts/tool.test.sh"
printf 'The tool.sh helper is a supporting tool.\n' >"$skill/design.md"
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

check "script with only its own test and a design.md mention fails" 1
grep -q "$skill/scripts/tool.sh" "$work/out" || {
  echo "FAIL error does not name the script"
  failures=$((failures + 1))
}
grep -q "Delete each script, or add its caller" "$work/out" || {
  echo "FAIL error does not name both ways out"
  failures=$((failures + 1))
}

printf 'Run it:\n\n```bash\n%s/scripts/tool.sh\n```\n' "$skill" >"$skill/SKILL.md"
git add -A
check "script called from its SKILL.md passes" 0

git rm -q -f "$skill/SKILL.md"
printf '#!/usr/bin/env bash\n"$(dirname "$0")/tool.sh"\n' >"$skill/scripts/caller.sh"
printf '#!/usr/bin/env bash\ntrue\n' >"$skill/scripts/caller.test.sh"
printf '```bash\nskills/demo/scripts/caller.sh\n```\n' >"$skill/SKILL.md"
git add -A
check "script called from a sibling script passes" 0

[ "$failures" -eq 0 ]
