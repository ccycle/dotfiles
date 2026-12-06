#!/usr/bin/env sh
# Classify and optionally remove the CURRENT herdr worktree.
# Safe only when invoked from inside a linked herdr worktree, never
# from the main checkout.

set -eu

show_usage() {
  cat <<'EOF'
Usage: cleanup-worktree.sh [OPTIONS]

Classify the current herdr worktree and remove it if it is merged to the
base branch and work was started on its branch. Merged means an ancestor
of the base, or the head of a merged GitHub/Forgejo pull request (see
branch-merged.sh).

When invoked from the main checkout this script refuses to run.

A repository can add two executables under .agents/cleanup-worktree/, run
from the worktree root with CLEANUP_WORKTREE_PATH, CLEANUP_WORKTREE_BRANCH
and CLEANUP_BASE_BRANCH set:
  check     read-only; a non-zero exit refuses the removal, and the first
            line of its stdout is shown as the reason. Runs on --dry-run too.
  teardown  runs after confirmation, before the removal; a non-zero exit
            aborts the removal.

Options:
  --base BRANCH  Branch the worktree must be merged into (default: the
                 branch origin/HEAD points to; fails if origin/HEAD is unset)
  --dry-run   Only classify, do not remove
  --force     Remove without confirmation (SAFE classification only)
  -h, --help  Show this help
EOF
}

base=""
dry_run=false
force=false

while [ "$#" -gt 0 ]; do
  arg=$1
  shift
  case "$arg" in
  --base)
    [ "$#" -gt 0 ] || {
      printf -- '--base needs a branch name\n' >&2
      exit 1
    }
    base=$1
    shift
    ;;
  --dry-run) dry_run=true ;;
  --force) force=true ;;
  -h | --help)
    show_usage
    exit 0
    ;;
  *)
    printf 'Unknown option: %s\n' "$arg" >&2
    show_usage
    exit 1
    ;;
  esac
done

command -v herdr >/dev/null 2>&1 || {
  printf 'herdr not found\n' >&2
  exit 1
}
command -v jq >/dev/null 2>&1 || {
  printf 'jq not found\n' >&2
  exit 1
}

# Use the worktree root, not $PWD, so running from a subdirectory still
# matches herdr's worktree path.
cwd=$(git rev-parse --show-toplevel 2>/dev/null) || {
  printf 'Not inside a git worktree.\n' >&2
  exit 1
}

# Locate the herdr worktree that contains the current directory
worktree_info=$(herdr worktree list --json 2>/dev/null | jq -r --arg path "$cwd" '
  .result.worktrees[]
  | select(.path == $path)
  | "\(.branch)\t\(.open_workspace_id // "")\t\(.is_linked_worktree)"
' 2>/dev/null)

if [ -z "$worktree_info" ]; then
  printf 'Not inside a herdr worktree.\n' >&2
  printf 'Open one first with: herdr worktree open <branch>\n' >&2
  exit 1
fi

ws_branch=$(printf '%s\n' "$worktree_info" | cut -f1)
ws_id=$(printf '%s\n' "$worktree_info" | cut -f2)
is_linked=$(printf '%s\n' "$worktree_info" | cut -f3)

# Never remove the main checkout (is_linked_worktree = false)
if [ "$is_linked" != "true" ]; then
  printf 'This is the main checkout (branch: %s). Refusing to remove.\n' "$ws_branch" >&2
  printf 'Run this inside a linked worktree instead.\n' >&2
  exit 1
fi

worktree_repo_root=$cwd

if [ -z "$base" ]; then
  base=$(git -C "$cwd" symbolic-ref --short refs/remotes/origin/HEAD 2>/dev/null) || {
    printf 'origin/HEAD is not set, so the base branch is unknown.\n' >&2
    printf 'Run: git remote set-head origin --auto   (or pass --base BRANCH)\n' >&2
    exit 1
  }
  base=${base#origin/}
fi

hook_dir="$worktree_repo_root/.agents/cleanup-worktree"
for hook_name in check teardown; do
  if [ -e "$hook_dir/$hook_name" ] && [ ! -x "$hook_dir/$hook_name" ]; then
    printf '%s exists but is not executable.\n' "$hook_dir/$hook_name" >&2
    exit 1
  fi
done
run_hook() {
  hook="$hook_dir/$1"
  [ -x "$hook" ] || return 0
  (
    cd "$worktree_repo_root"
    CLEANUP_WORKTREE_PATH=$worktree_repo_root CLEANUP_WORKTREE_BRANCH=$ws_branch CLEANUP_BASE_BRANCH=$base "$hook"
  )
}

# A Forgejo merge does not move the local base branch, and classification checks against it.
git -C "$cwd" fetch -q origin || {
  printf 'git fetch origin failed; cannot classify against an up-to-date %s.\n' "$base" >&2
  exit 1
}
base_wt=$(git -C "$cwd" worktree list --porcelain | awk -v ref="branch refs/heads/$base" '/^worktree /{p=substr($0, 10)} $0 == ref {print p}')
if [ -n "$base_wt" ]; then
  git -C "$base_wt" merge -q --ff-only "origin/$base"
else
  git -C "$cwd" fetch -q origin "$base:$base"
fi || {
  printf 'Could not fast-forward local %s to origin/%s.\n' "$base" "$base" >&2
  exit 1
}

# Return 0 if the branch has ever been worked on (reflog contains
# commit/rebase/merge/reset entries), 1 if never started (only the
# initial creation entry) or if no reflog is available.
branch_was_started() {
  branch="$1"
  entries=$(git -C "$worktree_repo_root" reflog show --format="%gs" "$branch" 2>/dev/null) || return 1
  [ -z "$entries" ] && return 1
  printf '%s\n' "$entries" | grep -qvE '^(branch: Created from|checkout:|rebase \(start\))'
}

# Classification: IN PROGRESS / NEVER STARTED / NOT MERGED / REFUSED / SAFE
status=""

if [ -n "$(git -C "$cwd" status --porcelain 2>/dev/null)" ]; then
  status="IN PROGRESS (uncommitted changes)"
elif ! branch_was_started "$ws_branch"; then
  status="NEVER STARTED (reflog shows only creation)"
else
  merged=0
  "$(dirname -- "$0")/branch-merged.sh" "$worktree_repo_root" "$ws_branch" "$base" || merged=$?
  case $merged in
  0)
    check_rc=0
    check_reason=$(run_hook check) || check_rc=$?
    if [ "$check_rc" -ne 0 ]; then
      status="REFUSED (${check_reason:-.agents/cleanup-worktree/check exited $check_rc})"
    else
      status="SAFE (started, merged to $base, clean)"
    fi
    ;;
  1) status="NOT MERGED (branch is not merged to $base)" ;;
  *)
    printf 'Could not decide whether %s is merged to %s.\n' "$ws_branch" "$base" >&2
    exit 1
    ;;
  esac
fi

printf '%s\t%s\t%s\n' "$ws_branch" "$status" "$cwd"

case "$status" in SAFE*) ;; *)
  printf 'Not removing this worktree.\n' >&2
  exit 1
  ;;
esac

if [ "$dry_run" = "true" ]; then
  printf '[dry-run] Would remove worktree (workspace: %s)\n' "${ws_id:-none, not open in herdr}"
  exit 0
fi

if [ "$force" = "false" ]; then
  printf 'Remove this worktree? [y/N] ' >&2
  read -r confirm
  [ "$confirm" != "y" ] && [ "$confirm" != "Y" ] && {
    printf 'Cancelled.\n' >&2
    exit 1
  }
fi

run_hook teardown || {
  printf 'The teardown hook failed; not removing %s.\n' "$ws_branch" >&2
  exit 1
}

# herdr worktree remove only accepts --workspace, so a worktree not open in
# any workspace goes through git. No --force: classification already required
# a clean tree, and git still refuses if it turned dirty meanwhile.
if [ -n "$ws_id" ]; then
  herdr worktree remove --workspace "$ws_id" --json 2>/dev/null
else
  git -C "$worktree_repo_root" worktree remove "$cwd"
fi || {
  printf 'Failed to remove worktree for %s\n' "$ws_branch" >&2
  exit 1
}
printf 'Removed worktree for %s\n' "$ws_branch"
