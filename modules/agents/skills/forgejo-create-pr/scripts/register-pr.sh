#!/usr/bin/env bash
set -euo pipefail

[ $# -eq 4 ] || {
  echo "usage: register-pr.sh <host> <repo> <pr-number> <title>" >&2
  exit 2
}
host="$1" repo="$2" number="$3" title="$4"

command -v herdr-contents >/dev/null || {
  echo "register-pr.sh: herdr-contents not in PATH; PR not registered on the workspace"
  exit 0
}
worktree="$(git rev-parse --show-toplevel)"
herdr-contents add "https://$host/$repo/pulls/$number" --kind pr --title "$title" --added-by forgejo-create-pr --cwd "$worktree"
herdr-contents sync --force --cwd "$worktree"
