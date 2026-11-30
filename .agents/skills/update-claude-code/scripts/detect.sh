#!/usr/bin/env bash
set -euo pipefail

repo_root="$(git rev-parse --show-toplevel)"
input_repo="ryoppippi/nix-claude-code"

locked_rev="$(jq -er '.nodes["nix-claude-code"].locked.rev' "$repo_root/flake.lock")"
upstream_rev="$(git ls-remote "https://github.com/$input_repo" HEAD | cut -f1)"
test -n "$upstream_rev"

latest_version_at() {
  curl -fsS "https://api.github.com/repos/$input_repo/contents/versions?ref=$1" |
    jq -er '.[].name | select(endswith(".json")) | rtrimstr(".json")' |
    sort -V | tail -1
}

echo "locked_rev=$locked_rev"
echo "upstream_rev=$upstream_rev"
if [ "$locked_rev" = "$upstream_rev" ]; then
  echo "status=up-to-date"
  exit 0
fi
echo "locked_version=$(latest_version_at "$locked_rev")"
echo "upstream_version=$(latest_version_at "$upstream_rev")"
echo "status=update-available"
