#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
hook="$here/one-pr-guard.py"
work=$(cd "$(mktemp -d /tmp/one-pr-guard-test.XXXXXX)" && pwd -P)
trap 'rm -rf "$work"' EXIT

mkdir "$work/bin"
cat >"$work/bin/curl" <<'STUB'
#!/bin/sh
for url; do :; done
[ -z "${FORGE_DOWN:-}" ] || exit 7
case "$url" in
https://forge.example/api/v1/repos/o/r/pulls\?*head=has-open) state=open label=has-open ;;
https://forge.example/api/v1/repos/o/r/pulls\?*head=has-merged) state=closed label=has-merged ;;
https://forge.example/api/v1/repos/o/r/pulls\?*head=has-closed) state=closed label=has-closed ;;
*) echo '[]'; exit 0 ;;
esac
printf '[{"state":"%s","head":{"label":"%s"},"html_url":"https://forge.example/o/r/pulls/1"}]\n' "$state" "$label"
STUB
cat >"$work/bin/gh" <<'STUB'
#!/bin/sh
case "$*" in
*"--repo github.com/o/r --head has-"*"--state all"*) echo '[{"url":"https://github.com/o/r/pull/1"}]' ;;
*) echo '[]' ;;
esac
STUB
chmod +x "$work/bin/curl" "$work/bin/gh"

g() { git -C "$1" -c user.name=t -c user.email=t@t -c commit.gpgsign=false -c core.hooksPath=/dev/null "${@:2}"; }
main="$work/main" wt="$work/wt"
git init -q -b main "$main"
g "$main" commit -q --allow-empty -m init
git -C "$main" remote add origin https://forge.example/o/r.git
git -C "$main" remote add github git@github.com:o/r.git
git -C "$main" worktree add -q "$wt" -b fresh

failures=0
expect() {
  local want=$1 cwd=$2 cmd=$3 out got=allow
  out=$(jq -nc --arg c "$cmd" --arg d "$cwd" '{tool_name:"Bash",tool_input:{command:$c},cwd:$d}' |
    PATH="$work/bin:$PATH" python3 "$hook")
  [ -z "$out" ] || got=$(jq -r '.hookSpecificOutput.permissionDecision' <<<"$out")
  if [ "$got" = "$want" ]; then
    printf 'ok   %-5s %q\n' "$got" "$cmd"
  else
    printf 'FAIL want %s, got %s for %q: %s\n' "$want" "$got" "$cmd" "$out"
    failures=$((failures + 1))
  fi
}

for state in open merged closed; do
  g "$wt" switch -q -C "has-$state"
  expect deny "$wt" 'fj -H "$host" pr create --repo "$repo" --base main "T" --body "b"'
  expect deny "$wt" 'gh pr create --fill'
  expect deny "$wt" 'gh pr create --web'
done
expect deny "$main" "cd $wt && git push && fj pr create T"
expect deny "$main" "fj -C $wt pr create T"
expect deny "$wt" 'GH_TOKEN=x gh pr create --fill'
expect deny "$wt" $'fj pr create T --body "$(cat <<\'EOF\'\nit\'s "quoted\nEOF\n)"'
expect allow "$wt" 'fj pr create --help'
expect allow "$wt" 'grep -rn "fj pr create" docs'
expect allow "$wt" 'fj pr view 1'
expect allow "$wt" 'fj pr create --head clean T'
expect allow "$wt" 'gh pr create -H someone:clean --fill'

g "$wt" switch -q fresh
expect allow "$wt" 'fj pr create T'
expect allow "$wt" 'gh pr create --fill'
expect deny "$wt" 'fj pr create --head has-merged T'
expect deny "$wt" 'fj pr create --head=has-open T'
expect deny "$wt" 'gh pr create -H has-closed --fill'
expect deny "$wt" 'fj pr create --head "$branch" T'
FORGE_DOWN=1 expect deny "$wt" 'fj pr create T'

g "$wt" switch -q has-open
g "$wt" switch -q fresh
expect allow "$wt" 'fj pr create T'
g "$wt" switch -q has-open
g "$wt" commit -q --allow-empty -m work
g "$wt" switch -q fresh
expect deny "$wt" 'fj pr create T'

g "$main" switch -q -c has-open-main
g "$main" commit -q --allow-empty -m work
g "$main" switch -q -c clean-main
expect allow "$main" 'fj pr create T'

wired=$(jq -r '.hooks.PreToolUse[] | select(.matcher == "Bash") | .hooks[].command' "$here/../settings.json")
if grep -q 'one-pr-guard.py' <<<"$wired"; then
  echo "ok   settings.json runs one-pr-guard.py on PreToolUse Bash"
else
  echo "FAIL settings.json does not run one-pr-guard.py on PreToolUse Bash"
  failures=$((failures + 1))
fi

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
