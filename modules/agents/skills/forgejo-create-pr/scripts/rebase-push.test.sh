#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
real_git="$(command -v git)"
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
cat >"$tmp/bin/git" <<STUB
#!/usr/bin/env bash
case "\$*" in *" push "*) echo push >>"$tmp/pushes" ;; esac
exec "$real_git" "\$@"
STUB
chmod +x "$tmp/bin/git"

# A branch one commit behind main on the remote, so the rebase rewrites its head and a push is due.
setup() {
  rm -rf "$tmp/remote.git" "$tmp/feature" "$tmp/other"
  : >"$tmp/pushes"
  git init -q --bare -b main "$tmp/remote.git"
  git clone -q "$tmp/remote.git" "$tmp/feature" 2>/dev/null
  git -C "$tmp/feature" commit -q --allow-empty -m base
  git -C "$tmp/feature" push -q origin main
  git -C "$tmp/feature" switch -q -c feature
  echo own >"$tmp/feature/own"
  git -C "$tmp/feature" add own
  git -C "$tmp/feature" commit -q -m own
  git -C "$tmp/feature" push -q origin feature
  git clone -q "$tmp/remote.git" "$tmp/other" 2>/dev/null
  git -C "$tmp/other" commit -q --allow-empty -m moved
  git -C "$tmp/other" push -q origin main
  : >"$tmp/pushes"
}

run() {
  PATH="$tmp/bin:$PATH" "$here/rebase-push.sh" "$tmp/feature" origin main "${1:-true}" >"$tmp/out" 2>/dev/null
  echo "$?:$(wc -l <"$tmp/pushes" | tr -d ' ')"
}

setup
check "push works: exit 0, one push" "$(run)" "0:1"

setup
git -C "$tmp/feature" config remote.origin.pushurl http://127.0.0.1:1/x.git
check "unreachable remote: exit 5 after three pushes" "$(run)" "5:3"
check "unreachable remote: own message" "$(cat "$tmp/out")" "push of feature failed: origin was unreachable after 3 attempts"

setup
printf '#!/bin/sh\necho denied >&2\nexit 1\n' >"$tmp/remote.git/hooks/pre-receive"
chmod +x "$tmp/remote.git/hooks/pre-receive"
check "rejecting remote: exit 1, not retried" "$(run)" "1:1"
check "rejecting remote: rejection message" "$(cat "$tmp/out")" "push of feature was rejected"

setup
git -C "$tmp/other" switch -q -c feature
git -C "$tmp/other" commit -q --allow-empty -m raced
check "stale lease: exit 1, not retried" "$(run "$real_git -C $tmp/other push -q -f origin feature")" "1:1"

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  exit 1
}
echo "all checks passed"
