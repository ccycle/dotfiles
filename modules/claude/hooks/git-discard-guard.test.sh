#!/usr/bin/env bash
set -euo pipefail

hook="$(cd "$(dirname "$0")" && pwd)/git-discard-guard.py"
work=$(mktemp -d /tmp/git-discard-guard-test.XXXXXX)
trap 'rm -rf "$work"' EXIT

repo() {
  git init -q "$work/$1"
  git -C "$work/$1" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q --allow-empty -m init
}
repo clean
repo dirty
echo edit >"$work/dirty/file"
mkdir "$work/norepo"

decision() {
  jq -nc --arg c "$2" --arg d "$work/$1" '{tool_name:"Bash",tool_input:{command:$c},cwd:$d}' |
    python3 "$hook" | jq -rs '.[0].hookSpecificOutput.permissionDecision // "none"'
}

failures=0
expect() {
  local want=$1 dir=$2 cmd=$3 got
  got=$(decision "$dir" "$cmd")
  if [ "$got" = "$want" ]; then
    printf 'ok   %-4s %-6s %q\n' "$got" "$dir" "$cmd"
  else
    printf 'FAIL want %s, got %s in %s: %q\n' "$want" "$got" "$dir" "$cmd"
    failures=$((failures + 1))
  fi
}

incident='git add -A && git commit -m x && git push origin HEAD; git switch -q demo-branch && git reset -q --hard ci-test-workflow && git push -f'
for cmd in "$incident" "git reset --hard" "git reset --hard HEAD~1" "git -C . reset -q --hard origin/main" "git checkout -- ." "git checkout ." "git restore ." "git restore --worktree . && ls"; do
  expect deny dirty "$cmd"
  expect none clean "$cmd"
done
for cmd in "git reset --soft HEAD~1" "git reset HEAD file" "git checkout main" "git checkout -- file" "git restore file" "git status; echo --hard" "ls -la"; do
  expect none dirty "$cmd"
done
expect none norepo "git reset --hard"
expect deny clean "git -C $work/dirty reset --hard"
expect deny clean "git -C ../dirty reset --hard"
expect deny clean "git -C$work/dirty reset --hard"
expect deny norepo "git -C $work/dirty checkout ."
expect deny clean "git -C $work/dirty restore ."
expect none dirty "git -C $work/clean reset --hard"
expect none clean "git -C $work/does-not-exist reset --hard"

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
