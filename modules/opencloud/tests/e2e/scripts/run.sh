#!/usr/bin/env bash
set -euo pipefail

e2e_dir="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
repo_root="$(git -C "$e2e_dir" rev-parse --show-toplevel)"
stack="$e2e_dir/scripts/stack.sh"
# shellcheck source=../../../static-reports/tests/lib/e2e-reports.sh
source "$e2e_dir/../../../static-reports/tests/lib/e2e-reports.sh"
service_name="opencloud"

if [ $# -gt 0 ]; then
  echo "Unknown option: $1" >&2
  echo "Usage: $0" >&2
  exit 1
fi

cleanup() {
  publish_e2e_report "$repo_root" "$service_name" "$e2e_dir/test-results/html" "e2e"
  "$stack" down
}
trap cleanup EXIT

"$stack" up

# shellcheck disable=SC1091
source "$e2e_dir/.state/env-for-playwright.sh"

cd "$e2e_dir"

# First run in a new worktree: node_modules isn't checked in, and without
# it `npx playwright test` silently fetches a standalone `playwright`
# package into npx's own cache instead of using this project's pinned
# `@playwright/test` — playwright.config.ts then fails to resolve that
# import. Installing once from the committed lockfile fixes it for good.
if [ ! -d node_modules ]; then
  echo "[e2e] installing Playwright test dependencies (first run in this worktree)..." >&2
  nix develop "$repo_root#e2e" -c npm ci
fi

nix develop "$repo_root#e2e" -c npx playwright test
