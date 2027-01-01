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
"worktree list") sed "${DETACHED:+s|\"branch\":\"feat-a\"|\"is_detached\":true|}" <<'JSON'
{"result":{"worktrees":[{"branch":"main","path":"/r"},{"branch":"feat-a","path":"/w/feat-a"},{"branch":"feat-b","path":"/w/feat-b"},{"branch":"feat-c","path":"/w/feat-c"},{"branch":"feat-ff","path":"/w/feat-ff"},{"branch":"feat-rb","path":"/w/feat-rb"},{"branch":"feat-new","path":"/w/feat-new"}]}}
JSON
  ;;
"agent list") echo '{"result":{"agents":[{"name":"feat-a","cwd":"/w/feat-a","pane_id":"p1","agent_status":"idle"},{"cwd":"/w/feat-b","pane_id":"p2","agent_status":"working"},{"cwd":"/w/feat-ff","pane_id":"p3","agent_status":"idle"},{"cwd":"/w/feat-rb","pane_id":"p4","agent_status":"idle"},{"cwd":"/w/feat-new","pane_id":"p5","agent_status":"idle"}]}}' ;;
"agent prompt")
  echo "$4" >>"$HERDR_LOG"
  echo "$1 $2 $3 $5 $6 $7" >>"$HERDR_LOG.args"
  n=$(($(wc -l <"$HERDR_LOG.args")))
  [ "$n" -gt "${STALLS:-0}" ] || { echo "{\"error\":{\"code\":\"agent_prompt_stalled\"}}"; exit 2; }
  ;;
"agent get") echo "{\"result\":{\"agent\":${AGENT_GET:-$IDLE}}}" ;;
"worktree create") echo "$*" >>"$START_LOG.create"; echo '{"result":{"root_pane":{"pane_id":"p9"},"workspace":{"workspace_id":"w9"},"worktree":{"path":"/w/x"}}}' ;;
"agent start") echo "$*" >>"$START_LOG"; echo "{\"result\":{\"type\":\"agent_started\",\"agent\":{\"agent\":\"$5\",\"agent_session\":${START_SESSION:-null}},\"argv\":[]}}" ;;
*) exit 1 ;;
esac
SH
chmod +x "$tmp/bin/herdr"
printf "#!/bin/sh\n" >"$tmp/bin/sleep"
chmod +x "$tmp/bin/sleep"
printf '#!/bin/sh\n[ "$1" = set-summary ] && echo "$4" >>"$SUMMARY_LOG"\n[ "$1" = note ] && echo "$4 $5" >>"$NOTE_LOG"\nexit 0\n' >"$tmp/bin/herdr-attachments"
chmod +x "$tmp/bin/herdr-attachments"
cat >"$tmp/bin/daglite" <<'SH'
#!/bin/bash
case "$1 $2" in
"issue validate")
  while [ $# -gt 2 ]; do
    case "$3" in
    --title) [ ${#4} -le 64 ] || { echo "title is ${#4} characters, the limit is 64" >&2; exit 2; } ;;
    --description) [ ${#4} -le 1024 ] || { echo "description is ${#4} characters, the limit is 1024" >&2; exit 2; } ;;
    esac
    shift 2
  done
  ;;
"issue add") printf "%s\n" "$@" >"$GRAPH_LOG"; echo I1 ;;
*) echo "$*" >>"$GRAPH_LOG" ;;
esac
SH
chmod +x "$tmp/bin/daglite"
cat >"$tmp/bin/curl" <<'SH'
#!/bin/sh
case "${ALL_LIMITED-}$*" in
1*remaining*) echo '{"data":{"result":[{"metric":{"agent":"claude-code","group":"claude","window":"5h"},"value":[0,"0"]},{"metric":{"agent":"opencode","group":"opencode/deepseek-v4.1-flash-free","window":"rate-limit"},"value":[0,"0"]}]}}' ;;
1*v1/models*) echo '{"data":[]}' ;;
*remaining*) echo '{"data":{"result":[{"metric":{"agent":"claude-code","group":"claude","window":"5h"},"value":[0,"0.95"]}]}}' ;;
*) echo '{"data":{"result":[]}}' ;;
esac
SH
chmod +x "$tmp/bin/curl"
export PATH="$tmp/bin:$PATH" HERDR_ENV=1 HERDR_LOG="$tmp/log" SUMMARY_LOG="$tmp/summary" START_LOG="$tmp/start" NOTE_LOG="$tmp/note" GRAPH_LOG="$tmp/graph" IDLE='{"agent_status":"idle"}'
printf 'do the thing\nDone when:\n- it works\n' >"$tmp/prompt"
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
repo="$tmp/repo"
git init -q --bare -b main "$tmp/origin.git"
git init -q -b main "$repo"
git -C "$repo" commit -q --allow-empty -m old
git -C "$repo" branch old
git -C "$repo" commit -q --allow-empty -m evidence
git -C "$repo" remote add origin "$tmp/origin.git"
git -C "$repo" push -q origin main
git -C "$repo" remote set-head origin main
cd "$repo"

check "idle agent in existing worktree receives the prompt" \
  bash -c "$here/dispatch.sh --into feat-a --prompt-file $tmp/prompt >/dev/null && grep -q . $tmp/log"
check "--into finds a detached worktree by its agent" \
  bash -c ": >$tmp/log && DETACHED=1 $here/dispatch.sh --into feat-a --prompt-file $tmp/prompt >/dev/null && grep -q 'do the thing' $tmp/log"
check "working agent is refused" bash -c "! $here/dispatch.sh --into feat-b --prompt-file $tmp/prompt"
check "worktree without agent is refused" bash -c "! $here/dispatch.sh --into feat-c --prompt-file $tmp/prompt"
check "branch without worktree is refused" bash -c "! $here/dispatch.sh --into nope --prompt-file $tmp/prompt"
check "--into with --name is refused" bash -c "! $here/dispatch.sh --into feat-a --name x --prompt-file $tmp/prompt"
check "sent prompt names the commit its evidence was read at" \
  bash -c ": >$tmp/log && $here/dispatch.sh --into feat-a --prompt-file $tmp/prompt >/dev/null &&
    grep -q 'do the thing' $tmp/log && grep -q \"read at commit \$(git rev-parse --short HEAD)\" $tmp/log"
mkdir -p "$tmp/not-a-repo"
check "dispatch outside a git checkout is refused" \
  bash -c "cd $tmp/not-a-repo && ! GIT_CEILING_DIRECTORIES=$tmp $here/dispatch.sh --into feat-a --prompt-file $tmp/prompt 2>/dev/null"

check "--base lacking HEAD still dispatches, evidence is the merge-base" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --name x --base old --kind claude --prompt-file $tmp/prompt >/dev/null &&
    grep -q \"read at commit \$(git rev-parse --short old)\" $tmp/log &&
    grep -q 're-checked against HEAD' $tmp/log"
check "--base containing HEAD names HEAD and adds no re-check note" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/prompt >/dev/null &&
    grep -q \"read at commit \$(git rev-parse --short HEAD)\" $tmp/log &&
    ! grep -q 're-checked against HEAD' $tmp/log"
: >"$tmp/log"
(cd "$repo" && "$here/dispatch.sh" --name x --base main --kind claude --prompt-file "$tmp/prompt" >/dev/null)
check "sent prompt tells the agent to check HEAD contains the evidence" \
  bash -c "grep -q \"is-ancestor \$(git -C $repo rev-parse --short HEAD) HEAD\" $tmp/log"
check "new worktree prompt appends the default push/PR instruction" \
  bash -c "grep -q 'Unless the task above says otherwise' $tmp/log &&
    grep -q 'only if the branch has no PR in any state' $tmp/log &&
    grep -q 'forgejo-create-pr' $tmp/log &&
    grep -q 'gh pr create' $tmp/log &&
    grep -q 'loop-engineering.md' $tmp/log &&
    ! grep -qiE 'do not (push|open a pr|merge)' $tmp/log"
check "--into prompt also appends the default push/PR instruction" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --into feat-a --prompt-file $tmp/prompt >/dev/null &&
    grep -q 'Unless the task above says otherwise' $tmp/log &&
    grep -q 'only if the branch has no PR in any state' $tmp/log"
check "--base lacking HEAD keeps both the re-check note and the push/PR instruction" \
  bash -c ": >$tmp/log && cd $repo && $here/dispatch.sh --name x --base old --kind claude --prompt-file $tmp/prompt >/dev/null &&
    grep -q 're-checked against HEAD' $tmp/log &&
    grep -q 'only if the branch has no PR in any state' $tmp/log"
printf '# Title here\nbody line\nDone when:\n- it works\n' >"$tmp/titled"
printf '\nfirst body line\nDone when:\n- it works\n' >"$tmp/untitled"
check "heading becomes the summary" \
  bash -c "cd $repo && : >$tmp/summary && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/titled >/dev/null && [ \"\$(cat $tmp/summary)\" = 'Title here' ]"
check "no heading falls back to first body line" \
  bash -c "cd $repo && : >$tmp/summary && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/untitled >/dev/null && [ \"\$(cat $tmp/summary)\" = 'first body line' ]"
check "--weight starts the routed kind and model" \
  bash -c "cd $repo && : >$tmp/start && $here/dispatch.sh --name x --base main --weight light --prompt-file $tmp/prompt >/dev/null 2>&1 &&
    grep -qx 'agent start x --kind claude --pane p9 -- --model sonnet' $tmp/start"
check "--weight with every agent limited fails naming the limit and starts nothing" \
  bash -c "cd $repo && : >$tmp/start && ! ALL_LIMITED=1 $here/dispatch.sh --name x --base main --weight light --prompt-file $tmp/prompt >/dev/null 2>$tmp/err &&
    grep -q 'every agent is rate limited or unavailable' $tmp/err && grep -q 'dispatch: opencode .* skipped' $tmp/err && [ ! -s $tmp/start ]"
check "--weight with --kind is refused" \
  bash -c "cd $repo && ! $here/dispatch.sh --name x --base main --weight light --kind claude --prompt-file $tmp/prompt 2>/dev/null"
check "worktree creation appends a note naming the kind and model" \
  bash -c "cd $repo && : >$tmp/note && $here/dispatch.sh --name x --base main --kind claude --model sonnet --prompt-file $tmp/prompt >/dev/null && grep -q '^--append .*: dispatched --kind claude --model sonnet$' $tmp/note"

printf '# Do it\n\nWhy it matters,\nover two lines.\n\nMore detail.\n\nDone when:\n\n- first item\n  continued here\n- second item\n\nUnrelated:\n- not a criterion\n' >"$tmp/criteria"
check "dispatch registers the issue with the prompt's title, description, criteria, worktree, branch and workspace" \
  bash -c "cd $repo && $here/dispatch.sh --name x --base main --kind claude --priority p1 --prompt-file $tmp/criteria >/dev/null &&
    diff <(printf '%s\n' issue add --check 'first item continued here' --check 'second item' --title 'Do it' \
      --description 'Why it matters, over two lines.' --priority p1 --worktree-path /w/x \
      --repository \$(git rev-parse --path-format=absolute --git-common-dir) --branch x --workspace w9 'observe worktree --issue I1 true' 'session attach --issue I1 --harness claude') $tmp/graph"
check "the started agent's kind, model and session become the issue's assignee" \
  bash -c "cd $repo && START_SESSION='{\"kind\":\"id\",\"value\":\"s-1\"}' $here/dispatch.sh --name x --base main --kind pi --model m1 --prompt-file $tmp/criteria >/dev/null &&
    tail -n 1 $tmp/graph | grep -qx 'session attach --issue I1 --harness pi --model m1 --session-id s-1'"
check "the prompt gives the agent its issue id and asks for sub-issues" \
  bash -c "cd $repo && : >$tmp/log && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/criteria >/dev/null &&
    grep -q 'Your daglite issue is I1' $tmp/log && grep -q 'daglite issue add --parent I1' $tmp/log &&
    grep -q 'daglite issue start' $tmp/log && grep -q 'daglite issue close' $tmp/log"
echo "no criteria here" >"$tmp/no-criteria"
check "--issue links the worktree to the existing issue and needs no Done when: list" \
  bash -c "cd $repo && : >$tmp/log && : >$tmp/graph && $here/dispatch.sh --name x --base main --kind claude --issue F1 --prompt-file $tmp/no-criteria >/dev/null &&
    grep -qx \"issue edit F1 --worktree-path /w/x --repository $(git -C $repo rev-parse --path-format=absolute --git-common-dir) --branch x --workspace w9\" $tmp/graph &&
    ! grep -q 'issue add' $tmp/graph && grep -q 'Your daglite issue is F1' $tmp/log"
check "--into neither registers an issue nor asks for sub-issues" \
  bash -c "cd $repo && : >$tmp/log && : >$tmp/graph && $here/dispatch.sh --into feat-a --prompt-file $tmp/criteria >/dev/null &&
    ! grep -q 'daglite issue' $tmp/log && ! grep -q . $tmp/graph"
check "a prompt without a Done when: list is refused before anything is created" \
  bash -c "cd $repo && : >$tmp/start && ! $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/no-criteria 2>$tmp/err >/dev/null &&
    grep -q 'no \"Done when:\" list' $tmp/err && ! grep -q . $tmp/start"
printf '# %065d\nDone when:\n- it works\n' 0 >"$tmp/long-title"
check "a too-long heading is refused with the daglite error before anything is created" \
  bash -c "cd $repo && rm -f $tmp/start.create && ! $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/long-title 2>$tmp/err >/dev/null &&
    grep -q 'title is 65 characters, the limit is 64' $tmp/err && [ ! -e $tmp/start.create ]"
{
  printf '# Long\n\n'
  printf 'x%.0s' $(seq 1025)
  printf '\n\nDone when:\n- it works\n'
} >"$tmp/long-description"
check "a description over 1024 characters is refused before anything is created" \
  bash -c "cd $repo && rm -f $tmp/start.create && ! $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/long-description 2>$tmp/err >/dev/null &&
    grep -q 'description is 1025 characters, the limit is 1024' $tmp/err && [ ! -e $tmp/start.create ]"
check "--into needs no Done when: list" \
  bash -c "cd $repo && $here/dispatch.sh --into feat-a --prompt-file $tmp/no-criteria >/dev/null"

git -C "$repo" checkout -q -b feat-a
echo x >"$repo/shared.nix"
git -C "$repo" add shared.nix
git -C "$repo" -c user.name=t -c user.email=t@t commit -q -m feat-a
git -C "$repo" checkout -q main
printf 'edit shared.nix please\nDone when:\n- it works\n' >"$tmp/overlap"
check "prompt naming a file an open worktree changes is refused with the branch" \
  bash -c "cd $repo && : >$tmp/start && ! $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/overlap 2>$tmp/err >/dev/null &&
    grep -q 'feat-a: shared.nix' $tmp/err && grep -q -- --into $tmp/err && ! grep -q . $tmp/start"
check "overlap check sees a detached worktree's changed files" \
  bash -c "cd $repo && ! DETACHED=1 $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/overlap 2>$tmp/err >/dev/null &&
    grep -q 'feat-a: shared.nix' $tmp/err"
check "--allow-overlap dispatches despite the overlap" \
  bash -c "cd $repo && $here/dispatch.sh --name x --base main --kind claude --allow-overlap --prompt-file $tmp/overlap >/dev/null 2>&1"
check "prompt naming no changed file prints no overlap warning" \
  bash -c "cd $repo && $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/prompt 2>$tmp/err >/dev/null && ! grep -q feat-a $tmp/err"

echo '{}' >"$tmp/session.jsonl"
EXPECT_RC=0
sends() {
  local rc=0
  : >"$HERDR_LOG.args"
  (cd "$repo" && STALLS=$1 AGENT_GET=$2 "$here/dispatch.sh" "${@:4}" --prompt-file "$tmp/prompt" >/dev/null 2>"$tmp/err") || rc=1
  [ "$(wc -l <"$HERDR_LOG.args")" -eq "$3" ] && [ "$rc" = "$EXPECT_RC" ]
}
refused() { EXPECT_RC=1 sends "$@" && grep -q "$REFUSAL" "$tmp/err"; }
waits() { sends "$@" && grep -q -- '--wait --until working' "$HERDR_LOG.args"; }
check "prompt is sent with --wait so a dropped prompt is noticed" waits 0 '' 1 --name x --base main --kind pi
check "a stalled prompt is resent and then succeeds" sends 2 '' 3 --name x --base main --kind pi
REFUSAL='agent x (kind pi) in pane p9 did not receive the prompt' \
  check "a prompt that never starts the agent fails naming the agent and pane" refused 9 '' 3 --name x --base main --kind pi
REFUSAL='agent p1 in feat-a did not receive the prompt' \
  check "--into also fails loudly when the prompt never starts the agent" refused 9 '' 3 --into feat-a
check "a stall on an agent that is already working is not resent" \
  sends 9 '{"agent_status":"working"}' 1 --name x --base main --kind claude
check "a stall on an agent whose session file exists is not resent" \
  sends 9 "{\"agent_status\":\"idle\",\"agent_session\":{\"kind\":\"path\",\"value\":\"$tmp/session.jsonl\"}}" 1 --name x --base main --kind pi

commit_file() { echo "$2" >"$repo/$2" && git -C "$repo" add "$2" && git -C "$repo" commit -q -m "$2" && git -C "$repo" checkout -q main; }
git branch -q feat-new main
git checkout -q -b feat-ff main && commit_file feat-ff ff.nix
git checkout -q -b feat-rb main && commit_file feat-rb rb.nix
git push -q origin feat-ff:main
git fetch -q origin
git checkout -q --detach origin/main
git cherry-pick feat-rb >/dev/null
git push -q origin HEAD:main
git checkout -q main
REFUSAL='feat-ff is already merged into origin/main; dispatch a new worktree with --name <new-branch> --base main' \
  check "--into a fast-forward-merged branch is refused" refused 0 '' 0 --into feat-ff
REFUSAL='feat-rb is already merged into origin/main' \
  check "--into a branch rebased at merge is refused" refused 0 '' 0 --into feat-rb
check "--into an unmerged branch still sends the prompt" sends 0 '' 1 --into feat-a
check "--into a new branch with no commits yet still sends the prompt" sends 0 '' 1 --into feat-new
printf 'edit ff.nix and rb.nix\nDone when:\n- it works\n' >"$tmp/merged-overlap"
check "overlap check ignores merged branches" \
  bash -c "! $here/dispatch.sh --name x --base main --kind claude --prompt-file $tmp/merged-overlap 2>&1 >/dev/null | grep -q 'open worktrees already change'"

exit "$failures"
