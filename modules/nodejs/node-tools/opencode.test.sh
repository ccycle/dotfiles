#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp=$(mktemp -d /tmp/opencode-wrapper-test.XXXXXX)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/project"
printf '#!/bin/sh\necho "$* ${OPENCODE_CONFIG_CONTENT-}"\n' >"$tmp/real"
chmod +x "$tmp/real"

failures=0
expect() {
  local want=$1 got
  shift
  got=$(cd "$tmp" && env -u OPENCODE_CONFIG_CONTENT real="$tmp/real" bash -euo pipefail "$here/opencode.sh" "$@" 2>&1) || got="exit $?"
  if [ "$got" != "$want" ]; then
    printf 'FAIL %s: want [%s], got [%s]\n' "$*" "$want" "$got"
    failures=$((failures + 1))
  fi
}

expect "--standalone "
expect '--standalone --auto {"model":"p/m"}' --auto --model p/m
expect '--standalone {"model":"p/m"}' --model=p/m
expect "--standalone project " project
expect "run --standalone -m p/m hi " run -m p/m hi
expect "mini --standalone --model p/m " mini --model p/m
expect "service stop " service stop
expect "--server http://h " --server http://h
expect "exit 1" --model 'a"b'

[ "$failures" -eq 0 ] || exit 1
echo "all passed"
