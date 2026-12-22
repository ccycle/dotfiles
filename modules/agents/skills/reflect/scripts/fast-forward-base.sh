#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: fast-forward-base.sh <remote> <base-branch>

Fetch <base-branch> from <remote> (the remote the PR was merged on) and
fast-forward the worktree of this repository that has it checked out
(usually the main checkout) to <remote>/<base-branch>. Uncommitted changes that the fast-forward does not
touch are kept.

Never merges, rebases, or discards anything: when a fast-forward is not
possible (diverged history, or local changes to files the update touches)
the worktree is left as is and the script exits 1.
EOF
}

die() {
  printf 'fast-forward-base: %s\n' "$*" >&2
  exit 1
}

case "${1:-}" in
-h | --help)
  usage
  exit 0
  ;;
"" | -*)
  usage >&2
  exit 1
  ;;
esac
[ $# -eq 2 ] || die "<remote> and <base-branch> are expected"
remote=$1 base=$2

"$(dirname "$0")/../../forgejo-create-pr/scripts/git-fetch-retry.sh" "$remote" "$base" || die "git fetch $remote $base failed"
base_wt=$(git worktree list --porcelain | awk -v ref="branch refs/heads/$base" '/^worktree /{p=substr($0, 10)} $0 == ref {print p}')
if [ -z "$base_wt" ]; then
  printf 'No worktree has %s checked out; nothing to fast-forward.\n' "$base"
  exit 0
fi
report_dirty_files() {
  local status path
  status=$(git -C "$base_wt" status --short --untracked-files=no)
  [ -n "$status" ] || return 0
  printf 'fast-forward-base: uncommitted changes in %s:\n%s\n' "$base_wt" "$status" >&2
  while IFS= read -r path; do
    case "$path" in
    modules/pi/settings.json) printf '  %s: written in place by pi (/model, pi config, pi install) through the ~/.pi/agent/settings.json symlink\n' "$path" >&2 ;;
    esac
  done < <(git -C "$base_wt" status --short --untracked-files=no | cut -c4-)
}

git -C "$base_wt" merge -q --ff-only "$remote/$base" ||
  {
    report_dirty_files
    false
  } ||
  die "could not fast-forward $base_wt to $remote/$base; it was left untouched. Resolve what blocks it there, then run: git -C '$base_wt' merge --ff-only $remote/$base"
printf '%s is at %s/%s (%s).\n' "$base_wt" "$remote" "$base" "$(git -C "$base_wt" rev-parse --short HEAD)"
