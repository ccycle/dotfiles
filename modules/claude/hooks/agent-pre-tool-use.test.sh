#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
hook="$here/agent-pre-tool-use.py"
work=$(cd "$(mktemp -d /tmp/agent-pre-tool-use-test.XXXXXX)" && pwd -P)
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin"
cat >"$work/bin/herdr" <<'STUB'
#!/bin/sh
[ "$1 $2" = "workspace get" ] || exit 2
case "$3" in
wTOP) printf '{"result":{"workspace":{"workspace_id":"wTOP","label":"top"}}}' ;;
wWORK) printf '{"result":{"workspace":{"workspace_id":"wWORK","label":"some-task"}}}' ;;
*) exit 1 ;;
esac
STUB
chmod +x "$work/bin/herdr"

git init -q "$work/main"
git -C "$work/main" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q --allow-empty -m init
git -C "$work/main" worktree add -q "$work/linked" -b linked
m="$work/main"

run_hook() {
  local workspace=$1 cwd=$2 tool=$3 args=$4
  jq -nc --arg t "$tool" --argjson a "$args" --arg c "$cwd" \
    '{toolCall:{id:"toolu_01",name:$t,args:$a},stepIdx:3,hookEventName:"PreToolUse",cwd:$c,workspacePaths:[$c],conversationId:"c",lastUserInput:"echo x > file"}' |
    env PATH="$work/bin:$PATH" HERDR_ENV=1 HERDR_WORKSPACE_ID="$workspace" python3 "$hook" antigravity
}

failures=0
expect() {
  local want=$1 workspace=$2 cwd=$3 tool=$4 args=$5 out got
  out=$(run_hook "$workspace" "$cwd" "$tool" "$args")
  if [ -z "$out" ]; then
    got=none
  elif jq -e '(keys == ["decision","reason"]) and .decision == "deny" and (.reason | length > 0)' <<<"$out" >/dev/null; then
    got=deny
  else
    got="invalid output: $out"
  fi
  if [ "$got" = "$want" ]; then
    printf 'ok   %-4s %-5s %s %s\n' "$got" "$workspace" "$tool" "$args"
  else
    printf 'FAIL want %s, got %s in %s: %s %s\n' "$want" "$got" "$workspace" "$tool" "$args"
    failures=$((failures + 1))
  fi
}
cmd() { jq -nc --arg c "$1" '{CommandLine:$c,WaitMsBeforeAsync:5000,toolSummary:"s"}'; }

o="$work/linked"
r=/Users/x/repo
expect deny wTOP "$r" write_file '{"Path":"/Users/x/repo/a.txt","Content":"one"}'
expect deny wTOP "$r" edit_file '{"Path":"relative/a.txt","Target":"one","Replacement":"two"}'
expect deny wTOP "$r" write_to_file '{"TargetFile":"/Users/x/repo/a.txt","CodeContent":"x"}'
expect deny wTOP "$r" rename_file '{"SourcePath":"/tmp/a","DestinationPath":"/Users/x/repo/b"}'
expect deny wTOP "$r" apply_patch '{"Patch":"*** Update File: a.txt"}'
expect none wTOP "$r" write_file '{"Path":"/tmp/prompt.md","Content":"x"}'
expect none wTOP "$r" edit_file '{"Path":"/private/tmp/claude-501/s/prompt.md","Target":"a","Replacement":"b"}'
expect none wTOP "$r" read_file '{"Path":"/Users/x/repo/a.txt"}'
expect deny wTOP "$r" run_command "$(cmd 'echo hi > b.txt')"
expect deny wTOP "$r" run_command "$(cmd 'git commit -m x')"
expect deny wTOP "$r" run_command "$(cmd "bash -c 'touch here'")"
expect none wTOP "$r" run_command "$(cmd 'git status && ls -la | head')"
expect none wTOP "$r" run_command "$(cmd 'echo hi > /tmp/prompt.md')"
expect none wTOP "$r" run_command '{"CommandLine":"echo hi > b.txt","Cwd":"/tmp"}'
expect none wWORK "$r" write_file '{"Path":"/Users/x/repo/a.txt","Content":"one"}'
expect none wWORK "$r" run_command "$(cmd 'echo hi > b.txt')"
expect none wWORK "$r" apply_patch '{"Patch":"*** Update File: a.txt"}'

expect deny wWORK "$m" write_file "$(jq -nc --arg p "$m/new/a.txt" '{Path:$p,Content:"x"}')"
expect deny wWORK "$m" edit_file '{"Path":"a.txt","Target":"x","Replacement":"y"}'
expect deny wWORK "$m" apply_patch '{"Patch":"*** Update File: a.txt"}'
expect none wWORK "$m" write_file "$(jq -nc --arg p "$o/a.txt" '{Path:$p,Content:"x"}')"
expect none wWORK "$m" read_file '{"Path":"a.txt"}'

expect deny wUNKNOWN "$r" write_file '{"Path":"/Users/x/repo/a.txt","Content":"one"}'
expect deny wTOP "$r" run_command '{"toolSummary":"no command line"}'

expect none wWORK "$o" run_command "$(cmd 'git reset --hard')"
echo dirty >"$o/dirty.txt"
expect deny wWORK "$o" run_command "$(cmd 'git reset --hard')"
rm "$o/dirty.txt"

git -C "$o" remote add origin https://forge.example/o/r.git
cat >"$work/bin/curl" <<'STUB'
#!/bin/sh
echo '[{"head":{"label":"linked"},"html_url":"https://forge.example/o/r/pulls/1"}]'
STUB
chmod +x "$work/bin/curl"
for agent_call in 'antigravity run_command CommandLine' 'pi bash command' 'opencode shell command'; do
  read -r agent tool key <<<"$agent_call"
  out=$(jq -nc --arg t "$tool" --arg k "$key" --arg c "$o" '{toolCall:{name:$t,args:{($k):"fj pr create T"}},cwd:$c}' |
    env PATH="$work/bin:$PATH" HERDR_ENV=1 HERDR_WORKSPACE_ID=wWORK python3 "$hook" "$agent")
  if jq -e '.decision == "deny" and (.reason | contains("already has a PR"))' <<<"$out" >/dev/null; then
    echo "ok   deny second PR ($agent)"
  else
    echo "FAIL second PR ($agent): $out"
    failures=$((failures + 1))
  fi
done

expect_deny_input() {
  local name=$1 input=$2 out
  shift 2
  out=$(printf '%s' "$input" | python3 "$hook" "$@")
  if jq -e '.decision == "deny"' <<<"$out" >/dev/null; then echo "ok   deny $name"; else
    echo "FAIL $name: $out"
    failures=$((failures + 1))
  fi
}
write_payload='{"toolCall":{"name":"write_file","args":{"Path":"/Users/x/a"}},"cwd":"/Users/x"}'
expect_deny_input "malformed payload" 'not json' antigravity
expect_deny_input "missing agent argument" "$write_payload"
expect_deny_input "unknown agent" "$write_payload" no-such-agent

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
