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
*) exit 1 ;;
esac
SH
chmod +x "$tmp/bin/herdr"
export PATH="$tmp/bin:$PATH" HERDR_ENV=1 HERDR_LOG="$tmp/log"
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

exit "$failures"
