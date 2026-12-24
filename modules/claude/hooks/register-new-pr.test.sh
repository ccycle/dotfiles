#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
hook="$here/register-new-pr.py"
work=$(mktemp -d /tmp/register-new-pr-test.XXXXXX)
trap 'rm -rf "$work"' EXIT

mkdir "$work/bin"
cat >"$work/bin/herdr-attachments" <<'EOF'
#!/bin/sh
echo "$*" >>"$CALL_LOG"
exit "$CALL_STATUS"
EOF
chmod +x "$work/bin/herdr-attachments"
export CALL_LOG="$work/calls.log" PATH="$work/bin:$PATH"
repo="$work/wt"
git init -q "$repo"
git -C "$repo" remote add origin https://forge.example/o/r.git

failures=0
run() {
  local herdr_env=$1 call_status=$2 stdout=$3 cmd=$4
  : >"$CALL_LOG"
  jq -nc --arg c "$cmd" --arg o "$stdout" --arg d "$repo" \
    '{tool_name:"Bash",tool_input:{command:$c},tool_response:{stdout:$o,stderr:""},cwd:$d}' |
    HERDR_ENV=$herdr_env CALL_STATUS=$call_status python3 "$hook" 2>/dev/null && status=0 || status=$?
  printf '%s %s' "$status" "$(cat "$CALL_LOG")"
}
expect() {
  local want=$1 got
  got=$(run "$2" "$3" "$4" "$5")
  if [ "$got" = "$want" ]; then
    printf 'ok   %q\n' "$5"
  else
    printf 'FAIL want [%s], got [%s] for %q\n' "$want" "$got" "$5"
    failures=$((failures + 1))
  fi
}

flags="--added-by register-new-pr --cwd $repo"
fj_out=$'remote: https://forge.example/o/r/compare/main...b\ncreated pull request #\u2068303\u2069: \u2068Fix x\u2069'
fj_add="add https://forge.example/o/r/pulls/303 --kind pr --title Fix x $flags"
gh_out=$'Creating pull request for b into main\nhttps://github.com/o/r/pull/12'
gh_add="add https://github.com/o/r/pull/12 --kind pr $flags"

expect "0 $fj_add" 1 0 "$fj_out" 'fj -H "$host" pr create --repo "$repo" --base main --head b "Fix x" --body "y"'
expect "0 $fj_add" 1 0 "$fj_out" 'git push -u origin HEAD && fj -H forge.example pr create "T" --body "$(cat body.md)"'
expect "0 $fj_add" 1 0 "$fj_out" 'fj -H h pr list && fj -H h pr create "T"'
expect "0 add https://forge.example/o/r/pulls/116 --kind pr --title Fix x $flags" 1 0 'created pull request #116: Fix x' 'fj pr create "Fix x"'
expect "0 $gh_add" 1 0 "$gh_out" 'gh pr create --fill'
expect "0 $gh_add" 1 0 "$gh_out" '/usr/bin/env true; gh pr create --title t --body b'
expect '2 ' 1 0 '' 'gh pr create --fill'
expect '2 ' 1 0 '' 'fj pr create "T"'
expect "2 $gh_add" 1 1 "$gh_out" 'gh pr create --fill'
git -C "$repo" remote set-url origin git@forge.example:o/r.git
expect "0 $fj_add" 1 0 "$fj_out" 'fj pr create "T"'
git -C "$repo" remote set-url origin ssh://git@forge.example:2222/o/r.git
expect "0 $fj_add" 1 0 "$fj_out" 'fj pr create "T"'
git -C "$repo" remote remove origin
expect '2 ' 1 0 "$fj_out" 'fj pr create "T"'
for cmd in 'gh pr create --web --title t --body b' 'gh pr create -w' 'fj pr create --help' 'gh pr create -h' 'grep -rn "fj pr create" docs' 'echo gh pr create' 'git commit -m "gh pr create"'; do
  expect '0 ' 1 0 "$gh_out" "$cmd"
done
expect '0 ' 0 0 "$gh_out" 'gh pr create --fill'
for cmd in 'fj -H h pr merge 7' 'gh pr merge 7 --squash' 'fj -H h pr close 7' 'gh pr ready'; do
  expect "0 sync --force --cwd $repo" 1 0 '' "$cmd"
done
expect '0 ' 1 0 '' 'gh pr merge 7 --web'
for cmd in 'fj -H h pr view 1' 'gh pr list' 'gh pr status' 'gh pr checks 7'; do
  expect "0 sync --cwd $repo" 1 0 '' "$cmd"
done
expect '0 ' 1 0 '' 'gh pr view 7 --web'

wired=$(jq -r '.hooks.PostToolUse[] | select(.matcher == "Bash") | .hooks[].command' "$here/../settings.json")
if grep -q 'register-new-pr.py' <<<"$wired"; then
  echo "ok   settings.json runs register-new-pr.py on PostToolUse Bash"
else
  echo "FAIL settings.json does not run register-new-pr.py on PostToolUse Bash"
  failures=$((failures + 1))
fi

[ "$failures" -eq 0 ]
