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
git init -q "$work/dots"
mkdir -p "$work/dots/modules/agents/skills" "$work/home"
touch "$work/dots/modules/agents/skills/.keep"
git -C "$work/dots" add .
git -C "$work/dots" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q -m init
git -C "$work/dots" worktree add -q "$work/dots-linked" -b linked
export HOME="$work/home"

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

d="$work/dots-linked"
for dir in .agents/skills .claude/skills .gemini/config/skills; do
  expect deny "Write under ~/$dir from a dotfiles worktree" "" Write "$d" "$HOME/$dir/x/y"
done
expect deny "NotebookEdit under deployed skills from a worktree" 1 NotebookEdit "$d" "$HOME/.claude/skills/x/nb.ipynb"
expect deny "relative path escaping into deployed skills" "" Edit "$d" "../home/.agents/skills/x/y"
expect none "Write inside the dotfiles worktree" 1 Write "$d" "$d/.agents/skills/x/y"
expect none "sibling of a deployed skills dir" "" Write "$d" "$HOME/.agents/skills-notes"
expect none "deployed skills from outside any checkout" 1 Write "$work/elsewhere" "$HOME/.agents/skills/x/y"
expect none "deployed skills from another repository's worktree" "" Write "$work/linked" "$HOME/.agents/skills/x/y"
expect none "deployed skills from the dotfiles main checkout" "" Write "$work/dots" "$HOME/.agents/skills/x/y"

reason=$(jq -nc --arg c "$d" --arg f "$HOME/.agents/skills/x/y" \
  '{tool_name:"Write",tool_input:{file_path:$f},cwd:$c}' | python3 "$hook" | jq -r .hookSpecificOutput.permissionDecisionReason)
for path in "$d/modules/agents/skills/" "$d/.agents/skills/"; do
  grep -qF "$path" <<<"$reason" || {
    echo "FAIL reason lacks $path: $reason"
    failures=$((failures + 1))
  }
done

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
