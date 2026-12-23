#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
hook="$here/register-new-pr.py"
work=$(mktemp -d /tmp/register-new-pr-test.XXXXXX)
trap 'rm -rf "$work"' EXIT

mkdir "$work/bin"
cat >"$work/bin/herdr-contents" <<'EOF'
#!/bin/sh
echo "$*" >>"$SYNC_LOG"
echo "{\"changed\": $SYNC_CHANGED}"
EOF
chmod +x "$work/bin/herdr-contents"
export SYNC_LOG="$work/sync.log" PATH="$work/bin:$PATH"

failures=0
run() {
  local herdr_env=$1 changed=$2 cmd=$3
  : >"$SYNC_LOG"
  jq -nc --arg c "$cmd" '{tool_name:"Bash",tool_input:{command:$c},cwd:"/repo/wt"}' |
    HERDR_ENV=$herdr_env SYNC_CHANGED=$changed python3 "$hook" 2>/dev/null && status=0 || status=$?
  printf '%s %s' "$status" "$(cat "$SYNC_LOG")"
}
expect() {
  local want=$1 got
  got=$(run "$2" "$3" "$4")
  if [ "$got" = "$want" ]; then
    printf 'ok   %q\n' "$4"
  else
    printf 'FAIL want [%s], got [%s] for %q\n' "$want" "$got" "$4"
    failures=$((failures + 1))
  fi
}

synced='0 sync --force --json --cwd /repo/wt'
expect "$synced" 1 true 'fj -H "$host" pr create --repo "$repo" --base main --head b "Fix x" --body "y"'
expect "$synced" 1 true 'git push -u origin HEAD && fj -H forgejo.example pr create "T" --body "$(cat body.md)"'
expect "$synced" 1 true 'gh pr create --fill'
expect "$synced" 1 true '/usr/bin/env true; gh pr create --title t --body b'
expect '2 sync --force --json --cwd /repo/wt' 1 false 'fj pr create "T"'
for cmd in 'gh pr create --web --title t --body b' 'gh pr create -w' 'grep -rn "fj pr create" docs' 'echo gh pr create' 'git commit -m "gh pr create"'; do
  expect '0 ' 1 true "$cmd"
done
expect '0 ' 0 true 'gh pr create --fill'
for cmd in 'fj -H h pr merge 7' 'gh pr merge 7 --squash' 'fj -H h pr close 7' 'gh pr ready'; do
  expect "$synced" 1 false "$cmd"
done
expect '0 ' 1 false 'gh pr merge 7 --web'
for cmd in 'fj -H h pr view 1' 'gh pr list' 'gh pr status' 'gh pr checks 7'; do
  expect '0 sync --json --cwd /repo/wt' 1 false "$cmd"
done
expect '0 ' 1 false 'gh pr view 7 --web'

wired=$(jq -r '.hooks.PostToolUse[] | select(.matcher == "Bash") | .hooks[].command' "$here/../settings.json")
if grep -q 'register-new-pr.py' <<<"$wired"; then
  echo "ok   settings.json runs register-new-pr.py on PostToolUse Bash"
else
  echo "FAIL settings.json does not run register-new-pr.py on PostToolUse Bash"
  failures=$((failures + 1))
fi

[ "$failures" -eq 0 ]
