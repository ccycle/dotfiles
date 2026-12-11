#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

mkdir -p "$tmp/bin" "$tmp/container"
printf 'top-secret-value' >"$tmp/secret"
printf 'top-secret-value' >"$tmp/container/same"
printf 'other' >"$tmp/container/other"
cat >"$tmp/bin/docker" <<'STUB'
#!/bin/sh
case "$1" in
ps) case "$*" in *project=pocket-id*service=pocket-id*) echo c0ffee ;; *project=twice*) printf 'a\nb\n' ;; esac ;;
exec) shift 2; exec sha256sum "$2" "$CONTAINER_ROOT$3" ;;
*) exit 64 ;;
esac
STUB
chmod +x "$tmp/bin/docker"

run() {
  PATH="$tmp/bin:$PATH" CONTAINER_ROOT="$tmp/container" bash -c '
    set -euo pipefail
    declare -A secret_paths=([pocket_id_encryption_key]="$SECRET" [missing]="$SECRET.absent")
    . "$0" "$@"' "$here/secret-hash-check.sh" "$@" >"$tmp/out" 2>"$tmp/err"
  echo $? >"$tmp/rc"
}

expect() {
  local name="$1" rc="$2" out="$3"
  if [ "$(cat "$tmp/rc")" = "$rc" ] && [ "$(cat "$tmp/out")" = "$out" ] &&
    ! grep -q "$(printf 'top-secret-value' | sha256sum | cut -d' ' -f1)\|top-secret-value" "$tmp/out" "$tmp/err"; then
    echo "ok   $name"
  else
    echo "FAIL $name (rc=$(cat "$tmp/rc") out=$(cat "$tmp/out") err=$(cat "$tmp/err"))"
    failures=$((failures + 1))
  fi
}

export SECRET="$tmp/secret"
run pocket_id_encryption_key pocket-id pocket-id /same
expect "same content prints match" 0 match
run pocket_id_encryption_key pocket-id pocket-id /other
expect "different content prints mismatch" 1 mismatch
run nope pocket-id pocket-id /same
expect "unknown secret name is an error" 2 ""
grep -q "unknown sops secret 'nope'" "$tmp/err" || {
  echo "FAIL unknown-name message"
  failures=$((failures + 1))
}
run missing pocket-id pocket-id /same
expect "unreadable secret is an error, not a mismatch" 2 ""
run pocket_id_encryption_key pocket-id pocket-id /absent
expect "missing container file is an error, not a mismatch" 2 ""
run pocket_id_encryption_key gone gone /same
expect "no running container is an error" 2 ""
run pocket_id_encryption_key twice twice /same
expect "several containers is an error" 2 ""
run pocket_id_encryption_key pocket-id pocket-id
expect "wrong argument count is an error" 2 ""

exit "$failures"
