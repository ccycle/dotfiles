#!/usr/bin/env bash
set -uo pipefail

repo_root="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
if [ -z "${HERDR_DRIVE_TEST_SHELL:-}" ]; then
  HERDR_DRIVE_TEST_SHELL=1 exec nix shell --inputs-from "$repo_root" herdr nixpkgs#fzf nixpkgs#python3 nixpkgs#cargo nixpkgs#rustc -c bash "$0"
fi
cargo build --release --quiet --manifest-path "$repo_root/modules/herdr/command-palette/Cargo.toml" || exit 1
export PATH="$repo_root/modules/herdr/command-palette/target/release:$PATH"

drive="$repo_root/.agents/skills/cli-shortcut-snapshot/scripts/herdr-drive.py"
config="$repo_root/modules/herdr/config.toml"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

check() {
  local name="$1"
  shift
  if "$@"; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    cat "$tmp/out"
    failures=$((failures + 1))
  fi
}

cleaned() {
  local directory
  directory="$(sed -n 's/^directory: //p' "$tmp/out")"
  [ -n "$directory" ] && [ ! -e "$directory" ] && ! pgrep -f -- "--session ${directory##*/}" >/dev/null
}

"$drive" "$config" "$repo_root" '\x02' ' ' 'split pane vertically' '\r' >"$tmp/out" 2>&1
check "palette splits the pane" grep -q 'panes=2' "$tmp/out"
check "success leaves nothing behind" cleaned

mkdir "$tmp/it's bin"
printf '#!/bin/sh\necho resolved\n' >"$tmp/it's bin/herdr-drive-marker"
chmod +x "$tmp/it's bin/herdr-drive-marker"
PATH="$PATH:$tmp/it's bin" "$drive" "$config" "$repo_root" "herdr-drive-marker >$tmp/marker"'\r' >"$tmp/out" 2>&1
check "pane keeps the caller's PATH" grep -qx resolved "$tmp/marker"

check "fails when herdr cannot start" bash -c '! "$0" "$1" /nonexistent >"$2" 2>&1' "$drive" "$config" "$tmp/out"
check "startup failure leaves nothing behind" cleaned

"$drive" --wait 60 "$config" "$repo_root" x >"$tmp/out" 2>&1 &
pid=$!
sleep 8
kill -TERM "$pid"
wait "$pid"
check "interrupted run exits by the signal" test "$?" -eq 143
check "interrupted run leaves nothing behind" cleaned

exit "$((failures > 0))"
