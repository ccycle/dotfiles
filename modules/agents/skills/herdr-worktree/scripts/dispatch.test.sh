#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

mkdir -p "$tmp/bin"
cat >"$tmp/bin/herdr" <<'SH'
#!/bin/sh
case "$1 $2" in
"worktree list") echo '{"result":{"worktrees":[{"branch":"main","path":"/r"},{"branch":"feat-a","path":"/w/feat-a"},{"branch":"feat-b","path":"/w/feat-b"},{"branch":"feat-c","path":"/w/feat-c"}]}}' ;;
"agent list") echo '{"result":{"agents":[{"cwd":"/w/feat-a","pane_id":"p1","agent_status":"idle"},{"cwd":"/w/feat-b","pane_id":"p2","agent_status":"working"}]}}' ;;
"agent prompt") echo "$4" >>"$HERDR_LOG" ;;
"worktree create") echo '{"result":{"root_pane":{"pane_id":"p9"},"workspace":{"workspace_id":"w9"}}}' ;;
"agent start") echo "$*" >>"$START_LOG" ;;
*) exit 1 ;;
esac
SH
chmod +x "$tmp/bin/herdr"
printf '#!/bin/sh\n[ "$1" = set-summary ] && echo "$4" >>"$SUMMARY_LOG"\n[ "$1" = note ] && echo "$4 $5" >>"$NOTE_LOG"\nexit 0\n' >"$tmp/bin/herdr-contents"
chmod +x "$tmp/bin/herdr-contents"
cat >"$tmp/bin/curl" <<'SH'
#!/bin/sh
case "$*" in
*remaining*) echo '{"data":{"result":[{"metric":{"agent":"claude-code","group":"claude","window":"5h"},"value":[0,"0.95"]}]}}' ;;
*) echo '{"data":{"result":[]}}' ;;
esac
SH
chmod +x "$tmp/bin/curl"
export PATH="$tmp/bin:$PATH" HERDR_ENV=1 HERDR_LOG="$tmp/log" SUMMARY_LOG="$tmp/summary" START_LOG="$tmp/start" NOTE_LOG="$tmp/note"
echo "do the thing" >"$tmp/prompt"

check "idle agent in existing worktree receives the prompt" \
  bash -c "$here/dispatch.sh --into feat-a --prompt-file $tmp/prompt >/dev/null && grep -q . $tmp/log"
check "working agent is refused" bash -c "! $here/dispatch.sh --into feat-b --prompt-file $tmp/prompt"
check "worktree without agent is refused" bash -c "! $here/dispatch.sh --into feat-c --prompt-file $tmp/prompt"
check "branch without worktree is refused" bash -c "! $here/dispatch.sh --into nope --prompt-file $tmp/prompt"
check "--into with --name is refused" bash -c "! $here/dispatch.sh --into feat-a --name x --prompt-file $tmp/prompt"
check "sent prompt names the commit its evidence was read at" \
  bash -c ": >$tmp/log && cd $here && $here/dispatch.sh --into feat-a --prompt-file $tmp/prompt >/dev/null &&
    grep -q 'do the thing' $tmp/log && grep -q \"read at commit \$(git rev-parse --short HEAD)\" $tmp/log"
mkdir -p "$tmp/not-a-repo"
check "dispatch outside a git checkout is refused" \
  bash -c "cd $tmp/not-a-repo && ! GIT_CEILING_DIRECTORIES=$tmp $here/dispatch.sh --into feat-a --prompt-file $tmp/prompt 2>/dev/null"

repo="$tmp/repo"
git init -q -b main "$repo"
git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m old
git -C "$repo" branch old
git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m evidence
check "--base lacking HEAD still dispatches, evidence is the merge-base" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --name x --base old --kind claude --prompt-file $tmp/prompt >/dev/null &&
    grep -q \"read at commit \$(git rev-parse --short old)\" $tmp/log &&
    grep -q 're-checked against HEAD' $tmp/log"
check "--base containing HEAD names HEAD and adds no re-check note" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/prompt >/dev/null &&
    grep -q \"read at commit \$(git rev-parse --short HEAD)\" $tmp/log &&
    ! grep -q 're-checked against HEAD' $tmp/log"
check "sent prompt tells the agent to check HEAD contains the evidence" \
  bash -c "grep -q \"is-ancestor \$(git -C $repo rev-parse --short HEAD) HEAD\" $tmp/log"
check "new worktree prompt appends the default push/PR instruction" \
  bash -c "grep -q 'Unless the task above says otherwise' $tmp/log &&
    grep -q 'push the branch and open a PR' $tmp/log &&
    grep -q 'forgejo-create-pr' $tmp/log &&
    grep -q 'gh pr create' $tmp/log &&
    grep -q 'loop-engineering.md' $tmp/log &&
    ! grep -qiE 'do not (push|open a pr|merge)' $tmp/log"
check "--into prompt also appends the default push/PR instruction" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --into feat-a --prompt-file $tmp/prompt >/dev/null &&
    grep -q 'Unless the task above says otherwise' $tmp/log &&
    grep -q 'push the branch and open a PR' $tmp/log"
check "--base lacking HEAD keeps both the re-check note and the push/PR instruction" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --name x --base old --kind claude --prompt-file $tmp/prompt >/dev/null &&
    grep -q 're-checked against HEAD' $tmp/log &&
    grep -q 'push the branch and open a PR' $tmp/log"
printf '# Title here\nbody line\n' >"$tmp/titled"
printf '\nfirst body line\n' >"$tmp/untitled"
check "heading becomes the summary" \
  bash -c "cd $repo && : >$tmp/summary && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/titled >/dev/null && [ \"\$(cat $tmp/summary)\" = 'Title here' ]"
check "no heading falls back to first body line" \
  bash -c "cd $repo && : >$tmp/summary && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/untitled >/dev/null && [ \"\$(cat $tmp/summary)\" = 'first body line' ]"
check "--weight starts the routed kind and model" \
  bash -c "cd $repo && : >$tmp/start && $here/dispatch.sh --name x --base main --weight light --prompt-file $tmp/prompt >/dev/null 2>&1 &&
    grep -qx 'agent start x --kind claude --pane p9 -- --model sonnet' $tmp/start"
check "--weight with --kind is refused" \
  bash -c "cd $repo && ! $here/dispatch.sh --name x --base main --weight light --kind claude --prompt-file $tmp/prompt 2>/dev/null"
check "worktree creation appends a note naming the kind and model" \
  bash -c "cd $repo && : >$tmp/note && $here/dispatch.sh --name x --base main --kind claude --model sonnet --prompt-file $tmp/prompt >/dev/null && grep -q '^--append .*: dispatched --kind claude --model sonnet$' $tmp/note"

git -C "$repo" checkout -q -b feat-a
echo x >"$repo/shared.nix"
git -C "$repo" add shared.nix
git -C "$repo" -c user.name=t -c user.email=t@t commit -q -m feat-a
git -C "$repo" checkout -q main
echo "edit shared.nix please" >"$tmp/overlap"
check "prompt naming a file an open worktree changes is refused with the branch" \
  bash -c "cd $repo && : >$tmp/start && ! $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/overlap 2>$tmp/err >/dev/null &&
    grep -q 'feat-a: shared.nix' $tmp/err && grep -q -- --into $tmp/err && ! grep -q . $tmp/start"
check "--allow-overlap dispatches despite the overlap" \
  bash -c "cd $repo && $here/dispatch.sh --name x --base main --kind claude --allow-overlap --prompt-file $tmp/overlap >/dev/null 2>&1"
check "prompt naming no changed file prints no overlap warning" \
  bash -c "cd $repo && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/prompt 2>$tmp/err >/dev/null && ! grep -q feat-a $tmp/err"

exit "$failures"
