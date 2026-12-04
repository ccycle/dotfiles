#!/usr/bin/env bash
set -uo pipefail

[ $# -gt 0 ] || {
  echo "usage: git-fetch-retry.sh <git fetch arguments...>" >&2
  exit 2
}

attempts=3
for ((try = 1; try <= attempts; try++)); do
  git fetch -q "$@" && exit 0
  [ "$try" -eq "$attempts" ] || sleep 1
done
exit 1
