#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

mkdir -p "$tmp/bin"
cat >"$tmp/bin/herdr" <<'EOF'
#!/bin/sh
case "$1 $2" in
"workspace report-metadata") echo "$*" >>"$META" ;;
*) exit 1 ;;
esac
EOF
cat >"$tmp/bin/nc" <<'EOF'
#!/bin/sh
request=$(cat)
case "$request" in
*workspace.list*) cat "$WS_JSON" ;;
*workspace.move_block*) printf '%s' "$request" | jq -c '.params.workspace_ids' >"$MOVED"; echo '{"result":{}}' ;;
esac
EOF
chmod +x "$tmp/bin/herdr" "$tmp/bin/nc"
export PATH="$tmp/bin:$PATH" HERDR_SOCKET_PATH="$tmp/herdr.sock" WS_JSON="$tmp/ws.json" MOVED="$tmp/moved" META="$tmp/meta"
pins="$tmp/herdr.pins"

ws() { jq -cn --arg id "$1" --arg label "$2" --arg kind "$3" '
  {workspace_id: $id, label: $label}
  + if $kind == "none" then {} else
      {worktree: {repo_key: "/r/.git", is_linked_worktree: ($kind == "linked")}} end'; }

# Live shape: two primaries for one repo; herdr nests worktrees under the older ID (wB, not wKJ).
fixture() {
  export HERDR_ACTIVE_WORKSPACE_ID=$1
  jq -s '{result: {workspaces: .}}' >"$WS_JSON" <<EOF
$(ws wKJ top primary)
$(ws wB dotfiles primary)
$(ws w1 alpha none)
$(ws wN1 feat-a linked)
$(ws w10 beta none)
$(ws wN2 feat-b linked)
EOF
}

expect() {
  local name=$1 want=$2 got
  got=$(cat "$MOVED")
  if [ "$got" = "$want" ]; then echo "ok   $name"; else
    echo "FAIL $name: want $want got $got"
    failures=$((failures + 1))
  fi
}

fixture wKJ
"$here/order-workspaces.sh" group
expect "group nests worktrees once, under the older primary" '["wKJ","wB","wN1","wN2","w1","w10"]'

printf 'w10\nwGONE\n' >"$pins"
fixture wKJ
"$here/order-workspaces.sh" up
expect "w10 pinned does not pin w1; up stops at the pin boundary" '["w10","wKJ","wB","wN1","wN2","w1"]'
[ "$(cat "$pins")" = w10 ] && echo "ok   closed workspace pruned from pins" || {
  echo "FAIL pins file: $(cat "$pins")"
  failures=$((failures + 1))
}

fixture wN2
"$here/order-workspaces.sh" pin
expect "pinning a worktree pins its group and puts it first among siblings" '["wB","wN2","wN1","w10","wKJ","w1"]'
grep -q "report-metadata wN2 --source workspace-pins --token pinned=" "$META" && echo "ok   pin marker reported" || {
  echo "FAIL no pin marker for wN2"
  failures=$((failures + 1))
}

fixture wN1
"$here/order-workspaces.sh" up
expect "unpinned worktree cannot pass a pinned sibling" '["wB","wN2","wN1","w10","wKJ","w1"]'

fixture wN2
"$here/order-workspaces.sh" pin
expect "unpinning drops the group pin" '["w10","wKJ","wB","wN1","wN2","w1"]'
grep -q "report-metadata wN2 --source workspace-pins --clear-token pinned" "$META" && echo "ok   pin marker cleared" || {
  echo "FAIL pin marker not cleared"
  failures=$((failures + 1))
}

exit "$failures"
