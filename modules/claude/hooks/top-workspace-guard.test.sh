#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
hook="$("$here/build-bins.sh")/top-workspace-guard"
settings="$here/../settings.json"
open_top="$here/../../herdr/open-top.sh"
work=$(mktemp -d /tmp/top-workspace-guard-test.XXXXXX)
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

decision() {
  local workspace=$1 tool=$2 input=$3
  jq -nc --arg t "$tool" --argjson i "$input" '{tool_name:$t,tool_input:$i,cwd:"/Users/x/repo"}' |
    env PATH="$work/bin:$PATH" HERDR_ENV=1 ${workspace:+HERDR_WORKSPACE_ID=$workspace} "$hook" |
    jq -rs '.[0].hookSpecificOutput.permissionDecision // "none"'
}

failures=0
expect() {
  local want=$1 workspace=$2 tool=$3 input=$4 got
  got=$(decision "$workspace" "$tool" "$input")
  if [ "$got" = "$want" ]; then
    printf 'ok   %-4s %-5s %s %s\n' "$got" "$workspace" "$tool" "$input"
  else
    printf 'FAIL want %s, got %s in %s: %s %s\n' "$want" "$got" "$workspace" "$tool" "$input"
    failures=$((failures + 1))
  fi
}
bash_in() { expect "$1" "$2" Bash "$(jq -nc --arg c "$3" '{command:$c}')"; }

expect deny wTOP Edit '{"file_path":"/Users/x/repo/file.md"}'
expect deny wTOP Write '{"file_path":"relative/file.md"}'
expect deny wTOP NotebookEdit '{"notebook_path":"/Users/x/repo/n.ipynb"}'
expect none wTOP Write '{"file_path":"/tmp/prompt.md"}'
expect none wTOP Write '{"file_path":"/private/tmp/claude-501/s/prompt.md"}'
expect deny wTOP Write '{"file_path":"/tmp/../Users/x/file"}'
expect none wWORK Edit '{"file_path":"/Users/x/repo/file.md"}'
expect none wWORK Write '{"file_path":"relative/file.md"}'
expect none wTOP Read '{"file_path":"/Users/x/repo/file.md"}'

for cmd in \
  'echo x > file' 'echo x >> modules/a.nix' 'echo x &> out' 'cat a | tee file' 'cat a | tee -a /Users/x/f' \
  'sed -i s/a/b/ f' "sed -i '' s/a/b/ f" 'sed -Ei s/a/b/ f' 'perl -pi -e s/a/b/ f' \
  'git commit -m x' 'git add -A && git commit -m x' 'git -C /Users/x/repo commit -m x' 'git apply p.diff' \
  'git checkout -- f' 'git checkout main' 'git switch main' 'git restore f' 'git reset --hard' 'git stash' \
  'cp a b' 'mv a b' 'rm f' 'touch f' 'mkdir d' 'ls; rm f' 'ls && rm -rf d' 'ls | xargs rm' 'FOO=1 rm f' \
  'sudo -n rm f' 'bash -c "echo x > f"' 'sh -c "git commit -m x"' 'echo "unterminated > f' \
  $'cat <<EOF > f\nbody\nEOF' $'ls\necho x > f'; do
  bash_in deny wTOP "$cmd"
  bash_in none wWORK "$cmd"
done

for cmd in \
  'ls -la' 'git status' 'git diff' 'git log --oneline' 'git fetch' 'git push origin HEAD' 'git worktree list' \
  'herdr workspace list | jq .' 'echo hi' 'echo hi > /dev/null' 'ls 2>&1' 'ls 2>/dev/null' 'ls 2>&1 | head' \
  'echo x > /tmp/prompt.md' 'cat > /private/tmp/claude-501/s/prompt.md' 'cp a /tmp/b' 'rm /tmp/prompt.md' \
  'tee /tmp/out' 'sed s/a/b/ f' 'perl -e "print 1"' 'git commit-tree --help' \
  $'cat > /tmp/p.md <<\'EOF\'\nuse > and git commit -m here\nEOF\nherdr workspace list' \
  $'cat <<\'EOF\' | herdr agent prompt w1 x\nrm -rf everything > file\nEOF' \
  'herdr agent prompt w1 "write it > to file; git commit"' \
  '~/.claude/skills/herdr-worktree/scripts/await-dispatch.sh feat-x 60' 'herdr agent read feat-x --source recent-unwrapped --lines 80' \
  'git fetch -q origin && ~/.claude/skills/cleanup-worktrees/scripts/branch-merged.sh "$(git rev-parse --show-toplevel)" feat-x origin/main' 'git reflog show feat-x'; do
  bash_in none wTOP "$cmd"
done

memory="$HOME/.claude/projects/p/memory/x.md"
expect none wTOP Write "$(jq -nc --arg f "$memory" '{file_path:$f}')"
expect none wTOP Edit "$(jq -nc --arg f "$memory" '{file_path:$f}')"
expect deny wTOP Write "$(jq -nc --arg f "$HOME/.claude/projects/p/x.jsonl" '{file_path:$f}')"
expect deny wTOP Write "$(jq -nc --arg f "$HOME/.claude/projects/p/memory/../../../settings.json" '{file_path:$f}')"
expect deny wTOP Write '{"file_path":"/Users/x/repo/modules/x.nix"}'

for cmd in \
  'perl -pi -e x /tmp/a/f' "perl -pi -e 's|a|b|' /private/tmp/claude-501/s/id/scratchpad/ui.html" \
  "sed -i '' s/a/b/ /tmp/f" 'sed -i s/a/b/ /tmp/f /tmp/g' 'sed -i -e s/a/b/ /tmp/f' 'cd /tmp/r && perl -pi -e x f' \
  'cd /tmp/r && git init && git add -A && git commit -m x' \
  'cd /tmp/hg && git init -q && git add -A && git commit -qm snap && .agents/run.sh --check t.tape' \
  'git -C /tmp/r commit -m x' 'git --git-dir=/tmp/r/.git --work-tree /tmp/r commit -m x' \
  'bash -c "cd /tmp/r && git commit -m x"' 'echo x > ~/.claude/projects/p/memory/x.md' \
  'echo x >> "$HOME/.claude/projects/p/memory/MEMORY.md"'; do
  bash_in none wTOP "$cmd"
done

for cmd in \
  'perl -pi -e x modules/f.nix' 'perl -pi -e x /tmp/a modules/f.nix' 'perl -pi -es/a/b/ modules/f /tmp/g' \
  'sed -i -f /tmp/s.sed modules/f.nix' 'sed -i s/a/b/' 'perl -pi -e x "$FILE"' \
  'git -C /tmp/r -C /Users/x/repo commit -m x' 'git -C "$dir" commit -m x' 'git -C /tmp/$x commit -m x' \
  'git --git-dir=/Users/x/repo/.git commit -m x' 'git --work-tree=/tmp/r commit -m x' \
  'GIT_DIR=/Users/x/repo/.git git -C /tmp/r commit -m x' \
  'cd "$dir" && git commit -m x' 'cd /tmp/r; git commit -m x' 'cd /tmp/r || git commit -m x' \
  'true || cd /tmp/r && git commit -m x' '(cd /tmp/r) && git commit -m x' 'cd /tmp/r | git commit -m x' \
  'cd /tmp/r && cd /Users/x/repo && git commit -m x' 'cd /tmp && rm "$REPO/f"'; do
  bash_in deny wTOP "$cmd"
done

expect none "" Read '{"file_path":"x"}'
expect deny "" Edit '{"file_path":"/Users/x/repo/file.md"}'
expect deny wMISSING Edit '{"file_path":"/Users/x/repo/file.md"}'

outside=$(jq -nc '{tool_name:"Edit",tool_input:{file_path:"/Users/x/f"},cwd:"/Users/x/repo"}' |
  env -u HERDR_ENV PATH="$work/bin:$PATH" "$hook" | jq -rs '.[0].hookSpecificOutput.permissionDecision // "none"')
if [ "$outside" = none ]; then echo "ok   none  outside herdr"; else
  echo "FAIL edit outside herdr was $outside"
  failures=$((failures + 1))
fi

for tool in Bash Edit Write NotebookEdit; do
  if jq -e --arg t "$tool" '
    .hooks.PreToolUse
    | any(.[]; (.matcher as $m | $t | test("^(?:" + $m + ")$"))
        and any(.hooks[]; .command | endswith("top-workspace-guard")))' "$settings" >/dev/null; then
    echo "ok   settings.json runs the guard for $tool"
  else
    echo "FAIL settings.json does not run top-workspace-guard for $tool"
    failures=$((failures + 1))
  fi
done

label=$(sed -n 's/^const TOP_LABEL: &str = "\(.*\)";$/\1/p' "$here/src/bin/top-workspace-guard.rs")
if grep -qF "label == \"$label\"" "$open_top"; then
  echo "ok   guard and open-top.sh agree on the top label"
else
  echo "FAIL guard TOP_LABEL differs from the label open-top.sh looks up"
  failures=$((failures + 1))
fi

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
