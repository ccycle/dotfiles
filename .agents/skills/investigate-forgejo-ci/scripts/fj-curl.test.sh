#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
bin="$(mktemp -d)"
trap 'rm -rf "$bin"' EXIT
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: expected [$3], got [$2]"
    failures=$((failures + 1))
  fi
}

fake_rbw() {
  printf '#!/bin/sh\n%s\n' "$1" >"$bin/rbw"
  chmod +x "$bin/rbw"
}

printf '#!/usr/bin/env bash\ncat "$2" >"%s/config"\necho "$1 ${*:3}" >"%s/argv"\ncat >"%s/stdin"\n' "$bin" "$bin" "$bin" >"$bin/curl"
chmod +x "$bin/curl"

fake_rbw 'echo "rbw is locked" >&2; exit 1'
out="$(PATH="$bin:$PATH" "$here/fj-curl.sh" forge.test https://forge.test/ 2>&1)"
check "fails when rbw is locked" "$?" 1
check "names rbw unlock when rbw fails" "$(grep -c 'run rbw unlock' <<<"$out")" 1

fake_rbw 'exit 0'
PATH="$bin:$PATH" "$here/fj-curl.sh" forge.test https://forge.test/ >/dev/null 2>&1
check "fails when rbw prints no token" "$?" 1

fake_rbw '[ "$1 $2" = "get forge.test" ] && echo s3cret-token'
out="$(PATH="$bin:$PATH" "$here/fj-curl.sh" forge.test -sf https://forge.test/api 2>&1 </dev/null)"
check "passes the curl args through" "$(cat "$bin/argv")" "-K -sf https://forge.test/api"
check "sends the host's rbw token as a curl config header" "$(cat "$bin/config")" 'header = "Authorization: token s3cret-token"'
check "never prints the token" "$(grep -c s3cret-token <<<"$out")" 0

PATH="$bin:$PATH" "$here/fj-curl.sh" forge.test -d @- https://forge.test/api <<<'{"body":"x"}'
check "leaves stdin to the caller's request body" "$(cat "$bin/stdin")" '{"body":"x"}'

exit "$failures"
