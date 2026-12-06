#!/usr/bin/env bash
# Regression test: an unmerged worktree is refused, and a merged, started, clean worktree that is not open in any
# herdr workspace (open_workspace_id: null) must be removed through git, never
# via `herdr worktree remove --workspace null`.
# Runs against a real temporary git repo; only herdr (needs a live server) and
# tart are stubbed. The stub herdr fails any `remove`, so a regression shows up
# as a failed removal and as a logged herdr remove call.
# Usage: cleanup-worktrees.test.sh
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
tmp="$(cd "$tmp" && pwd -P)"
trap 'rm -rf "$tmp"' EXIT
failures=0

check() { # check <name> <command...>
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

# Isolate git from the user's config (hooks, signing) and give it an identity.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 HOME="$tmp/home"
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
mkdir -p "$HOME" "$tmp/bin"

cat >"$tmp/bin/herdr" <<'EOF'
#!/bin/sh
echo "herdr $*" >>"$HERDR_LOG"
[ "$1" = workspace ] && [ "$2" = list ] && exec cat "$HERDR_WORKSPACES_JSON"
[ "$2" = list ] && exec cat "$HERDR_JSON"
exit 1
EOF
printf '#!/bin/sh\nexit 0\n' >"$tmp/bin/tart"
cat >"$tmp/bin/gh" <<'EOF'
#!/bin/sh
[ -z "${GH_FAIL:-}" ] || exit 1
printf '%s\n' "$GH_TIPS" | tr ' ' '\n'
EOF
cat >"$tmp/bin/curl" <<'EOF'
#!/bin/sh
cat "$CURL_JSON"
EOF
chmod +x "$tmp/bin/gh" "$tmp/bin/curl"

chmod +x "$tmp/bin/herdr" "$tmp/bin/tart"
export PATH="$tmp/bin:$PATH" HERDR_LOG="$tmp/herdr.log" HERDR_JSON="$tmp/list.json" HERDR_WORKSPACES_JSON="$tmp/workspaces.json" CURL_JSON="$tmp/curl.json"

repo="$tmp/repo"
git init -q --bare -b main "$tmp/origin.git"
git init -q -b main "$repo"
git -C "$repo" config url."$tmp/origin.git".insteadOf https://github.com/owner/repo
git -C "$repo" remote add origin https://github.com/owner/repo
export GH_TIPS=""
git -C "$repo" commit -q --allow-empty -m init
git -C "$repo" push -q origin main
add_worktree() { # add_worktree <branch>: one commit of work on a new branch off main
  git -C "$repo" worktree add -q -b "$1" "$tmp/$1"
  mkdir -p "$tmp/$1/sub" && touch "$tmp/$1/sub/$1"
  git -C "$tmp/$1" add sub && git -C "$tmp/$1" commit -q -m "work on $1"
}
# Merged only on origin, as a Forgejo merge leaves it: the script must sync local main itself.
add_worktree cleanup-test-single
git -C "$repo" push -q origin cleanup-test-single:main
add_worktree cleanup-test-unmerged

list_json() { # list_json <branch[=workspace-id]...>: listed worktrees, open in herdr only when an id is given
  local b
  printf '{"result":{"worktrees":[{"branch":"main","open_workspace_id":"w1","is_linked_worktree":false,"path":"%s"}' "$repo"
  for b in "$@"; do
    if [[ $b == *=* ]]; then
      printf ',{"branch":"%s","open_workspace_id":"%s","is_linked_worktree":true,"path":"%s"}' "${b%%=*}" "${b#*=}" "$tmp/${b%%=*}"
    else
      printf ',{"branch":"%s","open_workspace_id":null,"is_linked_worktree":true,"path":"%s"}' "$b" "$tmp/$b"
    fi
  done
  printf ']}}\n'
}
workspaces_json() { # workspaces_json <id:status>...: herdr workspace list with those agent statuses
  local first=true pair
  printf '{"result":{"workspaces":['
  for pair in "$@"; do
    $first || printf ','
    first=false
    printf '{"workspace_id":"%s","agent_status":"%s"}' "${pair%%:*}" "${pair#*:}"
  done
  printf ']}}\n'
}
has() { grep -qF -- "$2" <<<"$1"; } # has <haystack> <needle>
lacks() { ! has "$@"; }
no_herdr_remove() { ! grep -q 'worktree remove' "$HERDR_LOG" 2>/dev/null; }

# cleanup-worktree.sh: refuses a started but unmerged worktree.
list_json cleanup-test-unmerged >"$HERDR_JSON"
out=$(cd "$tmp/cleanup-test-unmerged" && "$here/cleanup-worktree.sh" --base main --force 2>&1)
check "unmerged --force refuses" has "$out" "NOT MERGED (branch is not merged to main)"
check "unmerged worktree kept" test -d "$tmp/cleanup-test-unmerged"

git -C "$repo" symbolic-ref --delete refs/remotes/origin/HEAD
# cleanup-worktree.sh: the base branch is never assumed; without --base it comes from origin/HEAD.
out=$(cd "$tmp/cleanup-test-unmerged" && "$here/cleanup-worktree.sh" --force 2>&1)
check "no --base and no origin/HEAD refuses" has "$out" "origin/HEAD is not set"
check "no --base and no origin/HEAD keeps worktree" test -d "$tmp/cleanup-test-unmerged"
git -C "$repo" remote set-head origin main >/dev/null
out=$(cd "$tmp/cleanup-test-unmerged" && "$here/cleanup-worktree.sh" --force 2>&1)
check "base from origin/HEAD" has "$out" "NOT MERGED (branch is not merged to main)"

# cleanup-worktree.sh: --base master syncs local master from origin and judges against it, not main.
git -C "$repo" push -q origin main:master
git -C "$repo" branch -q master main
add_worktree cleanup-test-master
git -C "$repo" push -q origin cleanup-test-master:master
list_json cleanup-test-master >"$HERDR_JSON"
out=$(cd "$tmp/cleanup-test-master" && "$here/cleanup-worktree.sh" --base main --dry-run 2>&1)
check "master branch is not merged to main" has "$out" "NOT MERGED (branch is not merged to main)"
out=$(cd "$tmp/cleanup-test-master" && "$here/cleanup-worktree.sh" --base master --force 2>&1)
check "--base master removes" has "$out" "Removed worktree for cleanup-test-master"
check "master worktree removed" test ! -e "$tmp/cleanup-test-master"

# cleanup-worktree.sh: removes the current worktree, even when run from a
# subdirectory of it.
list_json cleanup-test-single >"$HERDR_JSON"
out=$(cd "$tmp/cleanup-test-single/sub" && "$here/cleanup-worktree.sh" --base main --dry-run 2>&1)
check "single finds worktree from a subdirectory" has "$out" "SAFE (started, merged to main, clean)"
check "single dry-run shows no 'null' workspace" lacks "$out" null
out=$(cd "$tmp/cleanup-test-single/sub" && "$here/cleanup-worktree.sh" --base main --force 2>&1)
check "single --force succeeds" has "$out" "Removed worktree for cleanup-test-single"
check "single worktree removed" test ! -e "$tmp/cleanup-test-single"
check "single did not call herdr remove" no_herdr_remove

# cleanup-merged-worktrees.sh: scans all worktrees; it does not sync main, so merge locally.
add_worktree cleanup-test-merged
git -C "$repo" merge -q --ff-only cleanup-test-merged
list_json cleanup-test-merged >"$HERDR_JSON"
workspaces_json w1:idle >"$HERDR_WORKSPACES_JSON"
out=$(cd "$repo" && "$here/cleanup-merged-worktrees.sh" --base main --dry-run 2>&1)
check "merged dry-run lists candidate" has "$out" "Would remove worktree for cleanup-test-merged"
check "merged dry-run shows no 'null' workspace" lacks "$out" null
out=$(cd "$repo" && "$here/cleanup-merged-worktrees.sh" --base main --force 2>&1)
check "merged --force succeeds" has "$out" "Removed worktree for cleanup-test-merged"
check "merged worktree removed" test ! -e "$tmp/cleanup-test-merged"
check "merged did not call herdr remove" no_herdr_remove

# cleanup-merged-worktrees.sh: a merged worktree whose open workspace has a working or blocked agent is skipped.
for status in working blocked; do
  add_worktree "cleanup-test-$status"
  git -C "$repo" merge -q --ff-only "cleanup-test-$status"
  list_json "cleanup-test-$status=w2" >"$HERDR_JSON"
  workspaces_json "w2:$status" >"$HERDR_WORKSPACES_JSON"
  out=$(cd "$repo" && "$here/cleanup-merged-worktrees.sh" --base main --force 2>&1)
  check "$status agent is skipped with a reason" has "$out" "Skip cleanup-test-$status: agent is $status in its open workspace"
  check "$status agent worktree kept" test -d "$tmp/cleanup-test-$status"
  check "$status agent did not call herdr remove" no_herdr_remove
done

check "branches are kept" git -C "$repo" show-ref -q --verify refs/heads/cleanup-test-single refs/heads/cleanup-test-merged

# cleanup-worktree.sh: repository hooks under .agents/cleanup-worktree/.
add_hook_worktree() { # add_hook_worktree <branch> <check-body|-> <teardown-body|-> [noexec]: merged worktree whose branch carries the hooks
  add_worktree "$1"
  rm -rf "$tmp/$1/.agents"
  mkdir -p "$tmp/$1/.agents/cleanup-worktree"
  [ "$2" = - ] || printf '#!/bin/sh\n%s\n' "$2" >"$tmp/$1/.agents/cleanup-worktree/check"
  [ "$3" = - ] || printf '#!/bin/sh\n%s\n' "$3" >"$tmp/$1/.agents/cleanup-worktree/teardown"
  chmod +x "$tmp/$1/.agents/cleanup-worktree/"* 2>/dev/null || true
  [ "${4:-}" != noexec ] || chmod -x "$tmp/$1/.agents/cleanup-worktree/"*
  git -C "$tmp/$1" add -A && git -C "$tmp/$1" commit -q -m "hooks for $1"
  git -C "$repo" merge -q --ff-only "$1" && git -C "$repo" push -q origin main
  list_json "$1" >"$HERDR_JSON"
}
run_cleanup() { (cd "$tmp/$1" && "$here/cleanup-worktree.sh" "${@:2}" 2>&1); }

add_hook_worktree cleanup-test-check-refuses 'echo "pinned by something"; exit 1' -
out=$(run_cleanup cleanup-test-check-refuses --dry-run)
check "check hook refusal shows its reason" has "$out" "REFUSED (pinned by something)"
out=$(run_cleanup cleanup-test-check-refuses --force)
check "check hook refusal keeps worktree" test -d "$tmp/cleanup-test-check-refuses"

add_hook_worktree cleanup-test-teardown-fails - 'exit 1'
out=$(run_cleanup cleanup-test-teardown-fails --force)
check "failed teardown says so" has "$out" "teardown hook failed"
check "failed teardown keeps worktree" test -d "$tmp/cleanup-test-teardown-fails"

add_hook_worktree cleanup-test-teardown-ok - 'echo "$CLEANUP_WORKTREE_BRANCH $CLEANUP_BASE_BRANCH $(pwd -P) $CLEANUP_WORKTREE_PATH" >"$HOOK_LOG"'
export HOOK_LOG="$tmp/hook.log"
out=$(run_cleanup cleanup-test-teardown-ok --dry-run)
check "dry-run does not run teardown" test ! -e "$HOOK_LOG"
out=$(run_cleanup cleanup-test-teardown-ok --force)
check "teardown success removes" has "$out" "Removed worktree for cleanup-test-teardown-ok"
check "teardown got branch, base, cwd and path" test "$(cat "$HOOK_LOG")" = "cleanup-test-teardown-ok main $tmp/cleanup-test-teardown-ok $tmp/cleanup-test-teardown-ok"

add_hook_worktree cleanup-test-hook-not-executable true - noexec
out=$(run_cleanup cleanup-test-hook-not-executable --force)
check "non-executable hook fails hard" has "$out" "exists but is not executable"
check "non-executable hook keeps worktree" test -d "$tmp/cleanup-test-hook-not-executable"

# branch-merged.sh: squash and rebase merges, decided by the origin host's merged pull requests.
squashed="$tmp/squashed"
git clone -q "$tmp/origin.git" "$squashed"
git -C "$squashed" checkout -q -b squash-branch
git -C "$squashed" commit -q --allow-empty -m "feature"
git -C "$squashed" checkout -q main
git -C "$squashed" commit -q --allow-empty -m "squash of feature"
tip=$(git -C "$squashed" rev-parse squash-branch)
merged_status() { "$here/branch-merged.sh" "$squashed" squash-branch main >/dev/null 2>&1 && echo 0 || echo $?; }
check "ancestor is merged without asking the host" test "$("$here/branch-merged.sh" "$squashed" main main >/dev/null 2>&1 && echo 0 || echo $?)" = 0

git -C "$squashed" remote set-url origin https://github.com/owner/repo
export GH_TIPS="$tip"
check "github: merged pull request with the branch tip is merged" test "$(merged_status)" = 0
export GH_TIPS="0000000000000000000000000000000000000000"
check "github: merged pull request with another head is not merged" test "$(merged_status)" = 1
export GH_TIPS=""
check "github: no merged pull request is not merged" test "$(merged_status)" = 1
GH_FAIL=1 check "github: failing gh is an error" test "$(GH_FAIL=1 merged_status)" = 2

git -C "$squashed" remote set-url origin https://forge.example/owner/repo.git
printf '[{"merged":true,"head":{"sha":"%s"}}]\n' "$tip" >"$CURL_JSON"
check "forgejo: merged pull request with the branch tip is merged" test "$(merged_status)" = 0
printf '[{"merged":false,"head":{"sha":"%s"}}]\n' "$tip" >"$CURL_JSON"
check "forgejo: closed unmerged pull request is not merged" test "$(merged_status)" = 1

git -C "$squashed" remote set-url origin "$tmp/origin.git"
check "unsupported origin is an error" test "$(merged_status)" = 2

if [ "$failures" -ne 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "all passed"
