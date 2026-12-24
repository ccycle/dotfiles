#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

mkdir -p "$tmp/bin" "$tmp/home/.config/herdr"
cat >"$tmp/bin/herdr" <<'EOF'
#!/bin/sh
echo "$*" >>"$CALLS"
case "$1 $2" in
"workspace list") cat "$WS_JSON" ;;
"workspace create") printf '{"result":{"workspace":{"workspace_id":"wNEW"}}}' ;;
"workspace focus") ;;
"agent list") cat "$AG_JSON" ;;
"pane list") printf '{"result":{"panes":[{"pane_id":"wX:p1"}]}}' ;;
"agent start") ;;
"tab create") printf '{"result":{"tab":{"tab_id":"tNEW"},"root_pane":{"pane_id":"w2:pNEW"}}}' ;;
*) exit 1 ;;
esac
EOF
chmod +x "$tmp/bin/herdr"
export PATH="$tmp/bin:$PATH" HOME="$tmp/home" CALLS="$tmp/calls" WS_JSON="$tmp/ws.json" AG_JSON="$tmp/ag.json"

top_env() { printf "top_dir='%s'\ntop_kind='%s'\ntop_args=(%s)\n" "$1" "$2" "${3-}" >"$HOME/.config/herdr/top.env"; }
workspaces() { printf '{"result":{"workspaces":[%s]}}' "$1" >"$WS_JSON"; }
agents() { printf '{"result":{"agents":[%s]}}' "$1" >"$AG_JSON"; }
run() {
  : >"$CALLS"
  "$here/open-top.sh" >/dev/null 2>&1
}
called() { grep -qxF -- "$1" "$CALLS"; }
not_called() { ! grep -q -- "$1" "$CALLS"; }

rm -f "$HOME/.config/herdr/top.env"
workspaces ''
agents ''
check "fails when top.env is missing" bash -c '! "$0" >/dev/null 2>&1' "$here/open-top.sh"

top_env /work/repo opencode "--agent 'top dispatcher'"
workspaces '{"workspace_id":"w1","label":"other"}'
agents ''
run
check "creates top in the configured directory" called "workspace create --cwd /work/repo --label top --no-focus"
check "focuses the new workspace" called "workspace focus wNEW"
check "starts the configured agent kind with its arguments" called "agent start top --kind opencode --pane wX:p1 -- --agent top dispatcher"

workspaces '{"workspace_id":"w1","label":"other"},{"workspace_id":"w2","label":"top"}'
agents '{"workspace_id":"w1"}'
run
check "reuses an existing top" not_called "workspace create"
check "focuses an existing top" called "workspace focus w2"
check "starts the agent when top has none" called "agent start top --kind opencode --pane wX:p1 -- --agent top dispatcher"

for case in 'top:' 'top-2:top' 'top-3:top top-2'; do
  want=${case%%:*}
  list='{"workspace_id":"w2","pane_id":"w2:p1"}'
  for used in ${case#*:}; do list+=",{\"workspace_id\":\"w1\",\"name\":\"$used\"}"; done
  agents "$list"
  run
  check "$want: reuses top" not_called "workspace create"
  check "$want: opens a new tab in top" called "tab create --workspace w2 --cwd /work/repo --focus"
  check "$want: starts another agent in it" called "agent start $want --kind opencode --pane w2:pNEW -- --agent top dispatcher"
done

ensure() {
  : >"$CALLS"
  out=$("$here/open-top.sh" --ensure-only 2>/dev/null)
}

workspaces ''
agents ''
ensure
check "ensure-only: creates a missing top" called "workspace create --cwd /work/repo --label top --no-focus"
check "ensure-only: starts the agent" called "agent start top --kind opencode --pane wX:p1 -- --agent top dispatcher"
check "ensure-only: does not focus" not_called "workspace focus"
check "ensure-only: prints only the pane id" [ "$out" = wX:p1 ]

workspaces '{"workspace_id":"w2","label":"top"}'
agents '{"workspace_id":"w2","name":"top-2","pane_id":"w2:p2"},{"workspace_id":"w2","name":"top","pane_id":"w2:p1"}'
ensure
check "ensure-only: reuses the agent named top" [ "$out" = w2:p1 ]
check "ensure-only: creates nothing when an agent runs" not_called "create\|agent start\|workspace focus"

: >"$CALLS"
check "rejects unknown arguments" bash -c '! "$0" --nope >/dev/null 2>&1' "$here/open-top.sh"
check "rejects unknown arguments before calling herdr" [ ! -s "$CALLS" ]

top_env '' claude --x
check "fails when top_dir is empty" bash -c '! "$0" >/dev/null 2>&1' "$here/open-top.sh"

agents ''
top_env /work/repo claude
run
check "does not start an agent without top_args" not_called "agent start"

[ "$failures" -eq 0 ] && echo "all passed" || {
  echo "$failures failed"
  exit 1
}
