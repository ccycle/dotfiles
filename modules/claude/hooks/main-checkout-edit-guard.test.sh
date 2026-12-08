#!/usr/bin/env bash
set -euo pipefail

hook="$(cd "$(dirname "$0")" && pwd)/main-checkout-edit-guard.py"
work=$(cd "$(mktemp -d /tmp/main-checkout-edit-guard-test.XXXXXX)" && pwd -P)
trap 'rm -rf "$work"' EXIT

git init -q "$work/main"
git -C "$work/main" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q --allow-empty -m init
git -C "$work/main" worktree add -q "$work/linked" -b linked
git -C "$work/main" worktree add -q "$work/main/nested-linked" -b nested-linked
mkdir -p "$work/main/sub" "$work/elsewhere"
git init -q "$work/otherrepo"

decision() {
  local herdr=$1 tool=$2 cwd=$3 file=$4 key=file_path
  [ "$tool" = NotebookEdit ] && key=notebook_path
  jq -nc --arg t "$tool" --arg c "$cwd" --arg f "$file" --arg k "$key" \
    '{tool_name:$t,tool_input:{($k):$f},cwd:$c}' |
    HERDR_ENV="$herdr" python3 "$hook" | jq -rs '.[0].hookSpecificOutput.permissionDecision // "none"'
}

failures=0
expect() {
  local want=$1 label=$2 got
  shift 2
  got=$(decision "$@")
  if [ "$got" = "$want" ]; then
    printf 'ok   %-4s %s\n' "$got" "$label"
  else
    printf 'FAIL want %s, got %s: %s\n' "$want" "$got" "$label"
    failures=$((failures + 1))
  fi
}

m="$work/main"
expect deny "Edit existing path in main checkout" 1 Edit "$m" "$m/file.txt"
expect deny "Write new file in new subdirectory of main checkout" 1 Write "$m" "$m/new/dir/file.txt"
expect deny "NotebookEdit in main checkout" 1 NotebookEdit "$m" "$m/nb.ipynb"
expect deny "Edit from a subdirectory cwd" 1 Edit "$m/sub" "$m/file.txt"
expect deny "relative path resolves against cwd" 1 Edit "$m/sub" "x.txt"
expect none "linked worktree file" 1 Edit "$m" "$work/linked/file.txt"
expect none "linked worktree nested under the main checkout" 1 Edit "$m" "$m/nested-linked/file.txt"
expect none "session inside a linked worktree" 1 Edit "$work/linked" "$work/linked/file.txt"
expect none "file outside any repository" 1 Write "$m" "$work/elsewhere/file.txt"
expect none "file in another repository" 1 Edit "$m" "$work/otherrepo/file.txt"
expect none "HERDR_ENV unset" "" Edit "$m" "$m/file.txt"
expect none "HERDR_ENV=0" 0 Edit "$m" "$m/file.txt"
expect none "session outside any repository" 1 Edit "$work/elsewhere" "$m/file.txt"
expect none "non-edit tool" 1 Read "$m" "$m/file.txt"

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
