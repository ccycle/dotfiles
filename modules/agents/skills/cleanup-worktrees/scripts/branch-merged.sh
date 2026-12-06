#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: branch-merged.sh <repo-dir> <branch> <base>

Exit status:
  0  <branch> is merged into <base>
  1  not merged
  2  usage error, unsupported origin, or a failed pull request query

A branch is merged when its tip is an ancestor of <base>. Failing that, it is
merged when a merged pull request of origin has exactly the branch tip as its
head, which covers squash and rebase merges. The host is taken from origin:

  github.com        gh pr list --state merged
  other https host  Forgejo/Gitea API /api/v1/repos/<owner>/<repo>/pulls
                    (the 50 most recent closed pull requests)
EOF
}

die() {
  printf 'branch-merged: %s\n' "$*" >&2
  exit 2
}

case "${1:-}" in -h | --help)
  usage
  exit 0
  ;;
esac
[ $# -eq 3 ] || {
  usage >&2
  exit 2
}
repo=$1 branch=$2 base=$3

ancestor=0
git -C "$repo" merge-base --is-ancestor "$branch" "$base" 2>/dev/null || ancestor=$?
case $ancestor in
0) exit 0 ;;
1) ;;
*) die "cannot compare $branch with $base" ;;
esac

tip=$(git -C "$repo" rev-parse "$branch") || die "no such branch: $branch"
origin=$(git -C "$repo" config --get remote.origin.url) || die "no 'origin' remote"
origin=$(printf '%s' "${origin%.git}" | sed -E 's#^(https://)[^/@]*@#\1#')

case "$origin" in
https://github.com/* | git@github.com:*)
  command -v gh >/dev/null || die "gh not found in PATH"
  merged_tips=$(gh pr list -R "${origin#*github.com[/:]}" --state merged --head "$branch" --json headRefOid -q '.[].headRefOid') ||
    die "gh pr list failed (is gh authenticated? rbw locked?)"
  ;;
https://*)
  host=${origin%/*/*}
  merged_tips=$(curl -fsS "$host/api/v1/repos/${origin#"$host"/}/pulls?state=closed&limit=50" | jq -r '.[] | select(.merged) | .head.sha') ||
    die "could not list closed pull requests of $origin"
  ;;
*) die "unsupported origin: $origin" ;;
esac

grep -qxF "$tip" <<<"$merged_tips"
