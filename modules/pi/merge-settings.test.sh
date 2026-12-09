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

declared="$tmp/declared.json"
echo '{"defaultProvider":"ollama","theme":"dark","packages":["npm:a"]}' >"$declared"
live="$tmp/live/settings.json"

missing_file_gets_declared() {
  "$here/merge-settings.sh" "$declared" "$live" &&
    [ "$(jq -c . "$live")" = "$(jq -c . "$declared")" ]
}
check "missing live file is created from declared" missing_file_gets_declared

symlink_becomes_regular_file_and_target_is_untouched() {
  mkdir -p "$tmp/target"
  echo '{"defaultProvider":"old","lastChangelogVersion":"0.85.1"}' >"$tmp/target/s.json"
  ln -sf "$tmp/target/s.json" "$live"
  "$here/merge-settings.sh" "$declared" "$live" &&
    [ ! -L "$live" ] && [ "$(jq -r .defaultProvider "$live")" = ollama ] &&
    [ "$(jq -r .lastChangelogVersion "$live")" = 0.85.1 ] &&
    [ "$(jq -r .defaultProvider "$tmp/target/s.json")" = old ]
}
check "symlink is replaced by a regular file, target untouched" symlink_becomes_regular_file_and_target_is_untouched

runtime_keys_and_packages_survive() {
  echo '{"defaultProvider":"x","lastChangelogVersion":"0.86.0","packages":["npm:runtime"]}' >"$live"
  "$here/merge-settings.sh" "$declared" "$live" &&
    [ "$(jq -r .lastChangelogVersion "$live")" = 0.86.0 ] &&
    [ "$(jq -r .defaultProvider "$live")" = ollama ] &&
    [ "$(jq -c '.packages|sort' "$live")" = '["npm:a","npm:runtime"]' ]
}
check "runtime-only keys and packages survive, declared keys win" runtime_keys_and_packages_survive

idempotent() {
  cp "$live" "$tmp/before" && "$here/merge-settings.sh" "$declared" "$live" && cmp -s "$tmp/before" "$live"
}
check "second run changes nothing" idempotent

invalid_json_fails_and_keeps_file() {
  echo '{broken' >"$live"
  ! "$here/merge-settings.sh" "$declared" "$live" 2>"$tmp/err" &&
    grep -q 'not valid JSON' "$tmp/err" && [ "$(cat "$live")" = '{broken' ]
}
check "invalid live JSON fails with a message and keeps the file" invalid_json_fails_and_keeps_file

exit "$failures"
