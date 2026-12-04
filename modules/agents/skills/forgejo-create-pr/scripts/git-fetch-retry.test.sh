#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: expected [$3], got [$2]"
    failures=$((failures + 1))
  fi
}

mkdir "$tmp/bin"
cat >"$tmp/bin/git" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$FETCH_LOG"
if [ "$(wc -l <"$FETCH_LOG")" -le "$FETCH_FAILS" ]; then
  echo "error: cannot lock ref 'refs/remotes/origin/main'" >&2
  exit 1
fi
STUB
chmod +x "$tmp/bin/git"

run() {
  : >"$tmp/fetch.log"
  PATH="$tmp/bin:$PATH" FETCH_LOG="$tmp/fetch.log" FETCH_FAILS="$1" "$here/git-fetch-retry.sh" origin main 2>/dev/null
  echo "$?:$(wc -l <"$tmp/fetch.log" | tr -d ' ')"
}

check "succeeds first time: one fetch" "$(run 0)" "0:1"
check "lock error once: retried, exit 0" "$(run 1)" "0:2"
check "lock error twice: retried, exit 0" "$(run 2)" "0:3"
check "always fails: exit 1 after three fetches" "$(run 99)" "1:3"
check "passes its arguments to git fetch -q" "$(cat "$tmp/fetch.log" | sort -u)" "fetch -q origin main"

"$here/git-fetch-retry.sh" 2>/dev/null
check "no arguments: usage error" "$?" 2

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  exit 1
}
echo "all checks passed"
