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

fake_cat() {
  printf '#!/bin/sh\n[ "$1" = /run/secrets/agent-forgejo-token ] || exec /bin/cat "$@"\n%s\n' "$1" >"$bin/cat"
  chmod +x "$bin/cat"
}
host=forgejo.mac-mini-m4-pro.internal

printf '#!/usr/bin/env bash\ncat "$2" >"%s/config"\necho "$1 ${*:3}" >"%s/argv"\ncat >"%s/stdin"\n' "$bin" "$bin" "$bin" >"$bin/curl"
chmod +x "$bin/curl"

fake_cat 'echo "cat: $1: No such file or directory" >&2; exit 1'
out="$(PATH="$bin:$PATH" "$here/fj-curl.sh" "$host" https://forge.test/ 2>&1)"
check "fails when the token file is unreadable" "$?" 1
check "names the missing file" "$(grep -c /run/secrets/agent-forgejo-token <<<"$out")" 1

fake_cat 'exit 0'
PATH="$bin:$PATH" "$here/fj-curl.sh" "$host" https://forge.test/ >/dev/null 2>&1
check "fails when the token file is empty" "$?" 1

fake_cat 'echo s3cret-token'
PATH="$bin:$PATH" "$here/fj-curl.sh" other.test https://other.test/ >/dev/null 2>&1
check "refuses to send the token to another host" "$?" 1

out="$(PATH="$bin:$PATH" "$here/fj-curl.sh" "$host" -sf https://forge.test/api 2>&1 </dev/null)"
check "passes the curl args through" "$(cat "$bin/argv")" "-K -sf https://forge.test/api"
check "sends the agent token as a curl config header" "$(cat "$bin/config")" 'header = "Authorization: token s3cret-token"'
check "never prints the token" "$(grep -c s3cret-token <<<"$out")" 0

PATH="$bin:$PATH" "$here/fj-curl.sh" "$host" -d @- https://forge.test/api <<<'{"body":"x"}'
check "leaves stdin to the caller's request body" "$(cat "$bin/stdin")" '{"body":"x"}'

exit "$failures"
