#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

mkdir -p "$tmp/bin" "$tmp/herdr-bin"
cat >"$tmp/herdr-bin/herdr" <<'EOF'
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
chmod +x "$tmp/herdr-bin/herdr" "$tmp/bin/nc"
export PATH="$tmp/bin:$PATH" HERDR_BIN_PATH="$tmp/herdr-bin/herdr" HERDR_SOCKET_PATH="$tmp/herdr.sock" WS_JSON="$tmp/ws.json" MOVED="$tmp/moved" META="$tmp/meta"
pins="$tmp/herdr.pins"

ws() { jq -cn --arg id "$1" --arg label "$2" --arg kind "$3" --argjson tokens "${4-null}" '
  {workspace_id: $id, label: $label, tokens: $tokens}
  + if $kind == "none" then {} else
      {worktree: {repo_key: "/r/.git", is_linked_worktree: ($kind == "linked")}} end'; }

# Live shape: two primaries for one repo. The sidebar draws the whole repo as one block at its
# earliest member, primaries first, worktrees nested under the last primary.
fixture() {
  export HERDR_ACTIVE_WORKSPACE_ID=$1
  : >"$META"
  jq -s '{result: {workspaces: .}}' >"$WS_JSON" <<EOF
$(ws wKJ top primary)
$(ws wB dotfiles primary)
$(ws w1 alpha none "${W1_TOKENS-null}")
$(ws wN1 feat-a linked)
$(ws w10 beta none)
$(ws wN2 feat-b linked "${WN2_TOKENS-null}")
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

reported() {
  local name=$1 call=$2
  if grep -qF -- "$call" "$META"; then echo "ok   $name"; else
    echo "FAIL $name: no '$call' in: $(cat "$META")"
    failures=$((failures + 1))
  fi
}

fixture wKJ
"$here/order-workspaces.sh" group
expect "group keeps the repo as one block, worktrees once after its primaries" '["wKJ","wB","wN1","wN2","w1","w10"]'

printf 'w10\nwGONE\n' >"$pins"
fixture wKJ
"$here/order-workspaces.sh" up
expect "w10 pinned does not pin w1; up stops at the pin boundary" '["w10","wKJ","wB","wN1","wN2","w1"]'
[ "$(cat "$pins")" = w10 ] && echo "ok   closed workspace pruned from pins" || {
  echo "FAIL pins file: $(cat "$pins")"
  failures=$((failures + 1))
}
reported "divider under the last pinned workspace" "report-metadata w10 --source workspace-pins --token pin_divider="

fixture wN2
"$here/order-workspaces.sh" pin
expect "pinning a worktree pins its repo block and puts it first among siblings" '["wKJ","wB","wN2","wN1","w10","w1"]'
reported "pin marker reported" "report-metadata wN2 --source workspace-pins --token pinned="

fixture wN1
"$here/order-workspaces.sh" up
expect "unpinned worktree cannot pass a pinned sibling" '["wKJ","wB","wN2","wN1","w10","w1"]'

W1_TOKENS='{"pin_divider":"x"}' WN2_TOKENS='{"pinned":"x"}' fixture wN2
"$here/order-workspaces.sh" pin
expect "unpinning drops the repo block pin" '["w10","wKJ","wB","wN1","wN2","w1"]'
reported "pin marker cleared" "report-metadata wN2 --source workspace-pins --clear-token pinned"
reported "stale divider cleared" "report-metadata w1 --source workspace-pins --clear-token pin_divider"

printf '#!/bin/sh\necho "$*" >>"$META"\n' >"$tmp/bin/herdr"
chmod +x "$tmp/bin/herdr"
: >"$META"
fixture wN1
if HERDR_BIN_PATH= "$here/order-workspaces.sh" pin 2>/dev/null || [ -s "$META" ]; then
  echo "FAIL herdr must come from HERDR_BIN_PATH, never PATH: the keybinding shell inherits whatever environment the herdr server started in"
  failures=$((failures + 1))
else echo "ok   refuses to run without HERDR_BIN_PATH instead of calling herdr from PATH"; fi

exit "$failures"
