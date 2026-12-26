#!/usr/bin/env bash
set -euo pipefail

[ $# -eq 0 ] || {
  cat >&2 <<'USAGE'
usage: signing-ready.sh

Run from the repository before committing or rebasing. When commit.gpgsign is
true, sign a throwaway commit object with the configured signer, so a broken
signer stops here instead of in the middle of a rebase.

Exit status:
  0  commits are not signed, or signing works
  3  signing failed; the signer's message above names the fix
USAGE
  exit 2
}

[ "$(git config --bool commit.gpgsign || true)" = true ] || exit 0
git commit-tree -S -m signing-ready "$(git mktree </dev/null)" >/dev/null || {
  echo "signing-ready.sh: commit signing failed; clear the signer's blocker above (the key is a sops-nix file installed at activation) before committing or rebasing" >&2
  exit 3
}
