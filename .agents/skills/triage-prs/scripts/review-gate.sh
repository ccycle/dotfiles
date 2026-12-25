#!/usr/bin/env bash
set -euo pipefail

[ $# -eq 2 ] || {
  echo "usage: review-gate.sh <base> <head>  (prints auto or needs-human)" >&2
  exit 2
}

expectation_files=(
  'tests/cli-shortcut-snapshot/tapes/*.golden'
  '*.assertions'
  'modules/*/tests/e2e/specs/*'
  'modules/*/tests/e2e/fixtures/*'
  '*.test.sh'
)
gate_files=(
  '.agents/skills/triage-prs/*'
)

matches() {
  local path=$1 rule
  shift
  for rule in "$@"; do
    # shellcheck disable=SC2254
    case $path in $rule) return 0 ;; esac
  done
  return 1
}

diff="$(git diff --no-renames --name-status "$1...$2")"
verdict=auto
while IFS=$'\t' read -r status path; do
  [ -n "$status" ] || continue
  if [[ $path == \"* ]]; then
    echo "needs-human	$path	git-quoted path" >&2
    verdict=needs-human
  elif matches "$path" "${gate_files[@]}"; then
    echo "needs-human	$path	changes the review gate" >&2
    verdict=needs-human
  elif matches "$path" "${expectation_files[@]}" && [ "$status" != A ]; then
    echo "needs-human	$path	expectation file status $status" >&2
    verdict=needs-human
  else
    echo "auto	$path	$status" >&2
  fi
done <<<"$diff"
echo "$verdict"
