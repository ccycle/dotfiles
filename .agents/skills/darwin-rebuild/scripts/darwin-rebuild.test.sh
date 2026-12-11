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
cat >"$tmp/bin/nix" <<'STUB'
#!/bin/sh
case "$*" in
  *builtins.currentSystem*) printf aarch64-darwin ;;
  *darwinConfigurations*) printf testprofile ;;
esac
STUB
printf '#!/bin/sh\nexit 0\n' >"$tmp/bin/sudo"
printf '#!/bin/sh\nexit 0\n' >"$tmp/bin/attic"
chmod +x "$tmp/bin/nix" "$tmp/bin/sudo" "$tmp/bin/attic"

git_q() { git -C "$tmp/work" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }

git init -q --bare -b main "$tmp/origin.git"
git clone -q "$tmp/origin.git" "$tmp/work" 2>/dev/null
mkdir -p "$tmp/work/scripts"
cp "$here/darwin-rebuild.sh" "$tmp/work/scripts/"
git_q add -A && git_q commit -q -m base && git_q push -q origin main

run() {
  PATH="$tmp/bin:$PATH" sh "$tmp/work/scripts/darwin-rebuild.sh" testprofile >/dev/null 2>"$tmp/stderr"
  cat "$tmp/stderr"
}

check "HEAD equals origin/main: no note" "$(run)" ""

git_q checkout -q -b feature
git_q commit -q --allow-empty -m feature
note="$(run)"
check "HEAD not in origin/main: names comin" "$(echo "$note" | grep -c 'until comin deploys the next commit on main')" 1
check "HEAD not in origin/main: names the way back" "$(echo "$note" | grep -c 'comin deployment submit-latest')" 1

git_q push -q origin feature:main
check "HEAD merged into origin/main: no note" "$(run)" ""

git_q checkout -q --detach HEAD~1
git_q commit -q --allow-empty -m diverged
check "HEAD lacks origin/main: refuses, no note" "$(run | grep -c 'Refusing to switch')" 1

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  exit 1
}
echo "all checks passed"
