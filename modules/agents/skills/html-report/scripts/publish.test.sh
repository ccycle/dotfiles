#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/publish.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

mkdir -p "$work/bin" "$work/config/html-report" "$work/plain"
printf '#!/bin/sh\necho "$*" >>"%s/calls"\n' "$work" >"$work/bin/herdr-attachments"
chmod +x "$work/bin/herdr-attachments"
echo "dir=$work/reports" >"$work/config/html-report/destination"
echo '<title>t</title>' >"$work/page.html"
export PATH="$work/bin:$PATH" XDG_CONFIG_HOME="$work/config" HERDR_WORKSPACE_ID=w1

git init -q "$work/repo"
git -C "$work/repo" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/trunk

check() {
  local name="$1" expected="$2" dir="$3"
  rm -f "$work/calls"
  (cd "$dir" && "$script" "$work/page.html" slug) >"$work/out" 2>&1
  local status=$? actual=skipped
  [ -f "$work/calls" ] && actual=attached
  if [ "$status" = 0 ] && [ "$actual" = "$expected" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected $expected, got $actual (exit $status)"
    cat "$work/out"
    failures=$((failures + 1))
  fi
}

git -C "$work/repo" symbolic-ref HEAD refs/heads/trunk
check "default branch does not attach" skipped "$work/repo"

git -C "$work/repo" symbolic-ref HEAD refs/heads/feature
check "feature branch attaches" attached "$work/repo"

git -C "$work/repo" symbolic-ref --delete refs/remotes/origin/HEAD
check "unknown default branch attaches" attached "$work/repo"

GIT_CEILING_DIRECTORIES="$work" check "outside a repo attaches" attached "$work/plain"

exit "$failures"
