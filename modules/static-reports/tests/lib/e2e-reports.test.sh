#!/usr/bin/env bash
set -euo pipefail

lib_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=e2e-reports.sh
source "$lib_dir/e2e-reports.sh"

scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
data_dir="$scratch/static-reports"

old=202001010000
mkdir -p \
  "$data_dir/agent-reports/lite-harness" \
  "$data_dir/agent-reports/dotfiles" \
  "$data_dir/dora-metrics" \
  "$data_dir/some-branch/forgejo" \
  "$data_dir/e2e/stale-branch/forgejo" \
  "$data_dir/e2e/stale-branch/monitoring" \
  "$data_dir/e2e/fresh-branch/forgejo" \
  "$data_dir/e2e/mixed-branch/old-service" \
  "$data_dir/e2e/mixed-branch/new-service"
touch "$data_dir/dora-weekly.html"
echo report >"$data_dir/e2e/stale-branch/forgejo/index.html"
for d in \
  "$data_dir/agent-reports/lite-harness" \
  "$data_dir/agent-reports/dotfiles" \
  "$data_dir/some-branch/forgejo" \
  "$data_dir/e2e/stale-branch/forgejo" \
  "$data_dir/e2e/stale-branch/monitoring" \
  "$data_dir/e2e/mixed-branch/old-service"; do
  touch -t "$old" "$d"
done
touch -t "$old" "$data_dir/dora-metrics" "$data_dir/dora-weekly.html" "$data_dir/agent-reports"

prune_e2e_reports "$data_dir"

fail=0
expect_present() { [ -e "$1" ] || {
  echo "FAIL: pruned but must survive: ${1#"$scratch"/}" >&2
  fail=1
}; }
expect_absent() { [ ! -e "$1" ] || {
  echo "FAIL: survived but must be pruned: ${1#"$scratch"/}" >&2
  fail=1
}; }

expect_present "$data_dir/agent-reports/lite-harness"
expect_present "$data_dir/agent-reports/dotfiles"
expect_present "$data_dir/dora-metrics"
expect_present "$data_dir/dora-weekly.html"
expect_present "$data_dir/some-branch/forgejo"
expect_present "$data_dir/e2e/fresh-branch/forgejo"
expect_present "$data_dir/e2e/mixed-branch/new-service"
expect_absent "$data_dir/e2e/stale-branch"
expect_absent "$data_dir/e2e/mixed-branch/old-service"

prune_e2e_reports "$scratch/missing"

[ "$fail" -eq 0 ] || exit 1
echo "e2e-reports prune test passed."
