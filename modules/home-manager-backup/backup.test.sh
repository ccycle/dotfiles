#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

file="$tmp/settings.json"

echo old >"$file.backup"
echo new >"$file"
bash "$here/backup.sh" "$file"
check "moves the file despite an existing .backup" test ! -e "$file"
check "keeps the stale .backup untouched" test "$(cat "$file.backup")" = old
check "keeps the new content under a timestamped name" test "$(cat "$file".backup.* | tr -d '\n')" = new

echo again >"$file"
before="$(ls "$file".backup.* | wc -l)"
sleep 1
bash "$here/backup.sh" "$file"
check "a second collision adds one more file" test "$(ls "$file".backup.* | wc -l)" -eq $((before + 1))

echo third >"$file"
mkdir "$tmp/frozen-clock"
printf '#!/bin/sh\necho 20000101T000000\n' >"$tmp/frozen-clock/date"
chmod +x "$tmp/frozen-clock/date"
destination="$file.backup.20000101T000000"
echo squatter >"$destination"
PATH="$tmp/frozen-clock:$PATH" bash "$here/backup.sh" "$file"
check "picks a free name when the destination exists" test "$(cat "$destination")" = squatter -a "$(cat "$destination-1")" = third -a ! -e "$file"

check "fails without an argument" bash -c '! bash "$0" 2>/dev/null' "$here/backup.sh"

[ "$failures" -eq 0 ] && echo "backup.test.sh: ok"
exit "$failures"
