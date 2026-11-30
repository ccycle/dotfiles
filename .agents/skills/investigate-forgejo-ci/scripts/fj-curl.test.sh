#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
home="$(mktemp -d)"
trap 'rm -rf "$home"' EXIT
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: expected [$3], got [$2]"
    failures=$((failures + 1))
  fi
}

out="$(HOME="$home" "$here/fj-curl.sh" forge.test https://forge.test/ 2>&1)"
check "fails when keys.json is missing" "$?" 1
check "names fj auth login when keys.json is missing" "$(grep -c 'run fj auth login' <<<"$out")" 1

keys="$home/Library/Application Support/Cyborus.forgejo-cli"
mkdir -p "$keys"
echo '{"hosts":{"other.test":{"token":"s3cret-token"}}}' >"$keys/keys.json"
out="$(HOME="$home" "$here/fj-curl.sh" forge.test https://forge.test/ 2>&1)"
check "fails when only another host has a token" "$?" 1

mkdir "$home/bin"
printf '#!/bin/sh\ncat >"%s/config"\necho "$@" >"%s/argv"\n' "$home" "$home" >"$home/bin/curl"
chmod +x "$home/bin/curl"
echo '{"hosts":{"forge.test":{"token":"s3cret-token"}}}' >"$keys/keys.json"
out="$(HOME="$home" PATH="$home/bin:$PATH" "$here/fj-curl.sh" forge.test -sf https://forge.test/api 2>&1)"
check "passes the curl args through" "$(cat "$home/argv")" "-K - -sf https://forge.test/api"
check "sends the token as a curl config header" "$(cat "$home/config")" 'header = "Authorization: token s3cret-token"'
check "never prints the token" "$(grep -c s3cret-token <<<"$out")" 0

exit "$failures"
