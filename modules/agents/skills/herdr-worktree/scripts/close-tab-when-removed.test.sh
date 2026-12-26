#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'pkill -f -- "close-tab-when-removed.sh w$$:" 2>/dev/null; rm -rf "$tmp"' EXIT
failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

mkdir -p "$tmp/bin"
cat >"$tmp/bin/herdr" <<'SH'
#!/bin/sh
case "$1 $2" in
"worktree list")
  [ ! -e "$DOWN" ] || exit 1
  printf '{"result":{"worktrees":[%s]}}' "$(sed 's/.*/{"branch":"&"}/' "$BRANCHES" | paste -sd, -)" ;;
"tab close") echo "$3" >>"$CLOSED" ;;
*) exit 1 ;;
esac
SH
chmod +x "$tmp/bin/herdr"
export PATH="$tmp/bin:$PATH" BRANCHES="$tmp/branches" CLOSED="$tmp/closed" DOWN="$tmp/down"
: >"$CLOSED"

watch() { "$here/close-tab-when-removed.sh" "$1" "$2" 0.1 & }
remove() {
  grep -vx "$1" "$BRANCHES" >"$BRANCHES.new"
  mv "$BRANCHES.new" "$BRANCHES"
}
settle() { sleep 1; }
closed() { grep -qx "$1" "$CLOSED"; }
eventually_closed() {
  local i
  for i in $(seq 50); do
    closed "$1" && return
    sleep 0.2
  done
  return 1
}
open() { ! closed "$1"; }

printf 'main\nfeat-a\nfeat-b\nfeat-c\n' >"$BRANCHES"
watch w$$:t2 feat-a
watch w$$:t3 feat-b
watch w$$:t3 feat-c
settle
check "keeps the dispatching tab while its worktree exists" open w$$:t2

touch "$DOWN"
remove feat-a
settle
check "keeps the tab while herdr cannot list worktrees" open w$$:t2
rm "$DOWN"
settle
check "closes the dispatching tab once its worktree is removed" eventually_closed w$$:t2

remove feat-b
settle
check "keeps a tab while another worktree it dispatched is open" open w$$:t3
remove feat-c
settle
check "closes it when its last worktree is removed" eventually_closed w$$:t3

check "refuses missing arguments" bash -c '! "$0" w$$:t1 feat 2>/dev/null' "$here/close-tab-when-removed.sh"

exit "$failures"
