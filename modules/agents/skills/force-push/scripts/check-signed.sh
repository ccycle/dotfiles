#!/usr/bin/env bash
set -euo pipefail

remote="${1:?usage: check-signed.sh <remote>}"

if [ "$(git config --type=bool --get commit.gpgsign || echo false)" != "true" ]; then
  echo "commit.gpgsign is not true; skipping the signature check"
  exit 0
fi

unsigned=$(git log --format='%h %G? %s' HEAD --not --remotes="$remote" | awk '$2 != "G"')
if [ -n "$unsigned" ]; then
  echo "unsigned commits (status is not G); re-sign with git rebase --force-rebase or git commit --amend, never git commit-tree without -S:" >&2
  echo "$unsigned" >&2
  exit 1
fi
echo "every commit not on $remote is signed"
