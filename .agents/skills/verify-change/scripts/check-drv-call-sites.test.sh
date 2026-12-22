#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-drv-call-sites.py"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

git init -q "$work"
mkdir -p "$work/modules/foo"

check() {
  local name="$1" expected="$2"
  python3 "$script" "$work" >"$work.out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected, got $actual"
    cat "$work.out"
    failures=$((failures + 1))
  fi
}

echo 'foo = callPackage ./modules/foo/drv.nix { };' >"$work/flake.nix"
check "single call site passes" 0

echo '{ pkgs, ... }: { home.packages = [ (pkgs.callPackage ./drv.nix { }) ]; }' >"$work/modules/foo/home.nix"
check "second call site from another file fails" 1

rm "$work.out"
exit "$failures"
