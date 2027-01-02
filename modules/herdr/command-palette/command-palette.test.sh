#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(git -C "$here" rev-parse --show-toplevel)"
if ! command -v cargo >/dev/null; then
  PATH="$(nix build --inputs-from "$repo_root" nixpkgs#cargo nixpkgs#rustc --no-link --print-out-paths | grep -v -- '-man$' | sed 's|$|/bin|' | paste -sd: -):$PATH"
fi
cargo build --release --quiet --manifest-path "$here/Cargo.toml" || exit 1
palette="$here/target/release/herdr-command-palette"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

check() {
  local name="$1"
  shift
  if "$@"; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

nix shell --inputs-from "$repo_root" herdr -c herdr --default-config >"$tmp/default-config.toml" || exit 1

mkdir -p "$tmp/bin" "$tmp/home/.config/herdr"

cat >"$tmp/bin/fzf" <<'EOF'
#!/bin/sh
printf '%s\n' "$@" >"$FZF_ARGS"
cat >"$FZF_INPUT"
if [ -n "${FZF_EXIT:-}" ]; then
  exit "$FZF_EXIT"
fi
tr '\0' '\n' <"$FZF_INPUT" | grep -F -- "$FZF_SELECT_MATCH" | head -n 1
EOF
chmod +x "$tmp/bin/fzf"

cat >"$tmp/bin/herdr" <<'EOF'
#!/bin/sh
if [ "$*" = "--default-config" ]; then
  exec cat "$HERDR_DEFAULT_CONFIG"
fi
echo "$*" >>"$HERDR_CALLS"
EOF
chmod +x "$tmp/bin/herdr"

export PATH="$tmp/bin:$PATH"
export HOME="$tmp/home"
export FZF_ARGS="$tmp/fzf.args"
export FZF_INPUT="$tmp/fzf.input"
export HERDR_CALLS="$tmp/herdr.calls"
export HERDR_DEFAULT_CONFIG="$tmp/default-config.toml"
export COLUMNS=200
unset HERDR_CONFIG_PATH HERDR_BIN_PATH

check "fails when config.toml is missing" bash -c '! "$0" >/dev/null 2>&1' "$palette"

cat >"$tmp/test-config.toml" <<EOF
[keys]
remove_worktree = "prefix+d"

[[keys.command]]
key = ["ctrl+shift+left", "prefix+left"]
type = "shell"
description = "focus back"
command = "printf 'ran-shell\n' > '$tmp/shell.out'"

[[keys.command]]
key = "prefix+ctrl+r"
type = "plugin_action"
description = "toggle reviewr"
command = "persiyanov.reviewr.toggle"

[[keys.command]]
key = "prefix+m"
type = "popup"
command = '''
printf 'ran-popup\n' > '$tmp/popup.out'
'''

[[keys.command]]
key = "prefix+/"
type = "popup"
description = "command palette"
command = "herdr-command-palette"
EOF

export HERDR_CONFIG_PATH="$tmp/test-config.toml"

FZF_EXIT=130 "$palette" >/dev/null 2>&1
check "exits 0 when fzf is cancelled" [ "$?" -eq 0 ]
check "excludes herdr-command-palette from fzf list" bash -c '! grep -q "command palette" "$0"' "$FZF_INPUT"
check "formats key array with slash separator" grep -q "ctrl+shift+left / prefix+left" "$FZF_INPUT"
check "uses command text fallback when description is omitted" grep -q "ran-popup" "$FZF_INPUT"

check "wide layout puts key and description on one aligned line" perl -0777ne 'exit !/prefix\+ctrl\+r\e\[0m {2,}toggle reviewr/' "$FZF_INPUT"

COLUMNS=30 FZF_EXIT=130 "$palette" >/dev/null 2>&1
check "narrow layout puts the description indented under the key" perl -0777ne 'exit !/prefix\+ctrl\+r\e\[0m\n    toggle reviewr/' "$FZF_INPUT"

check "category headers appear in prefix+? order" perl -0777ne 'exit !/\e\[2mglobal\e.*\e\[2mworkspaces \/ tabs\e.*\e\[2mpanes\e.*\e\[2mcustom\e/s' "$FZF_INPUT"
check "reload config is under global" perl -0777ne 'exit !/\e\[2mglobal\e\[0m\0[^\0]*reload config\0/' "$FZF_INPUT"
check "toggle reviewr is under custom" perl -0777ne 'exit !/\e\[2mcustom\e.*toggle reviewr/s' "$FZF_INPUT"

FZF_SELECT_MATCH="global" "$palette" >"$tmp/header.out" 2>&1
check "selecting a header exits 0" [ "$?" -eq 0 ]
check "selecting a header prints nothing" [ ! -s "$tmp/header.out" ]

rm -f "$tmp/shell.out"
FZF_SELECT_MATCH="focus back" "$palette" >/dev/null 2>&1
waited=0
while [ ! -f "$tmp/shell.out" ] && [ "$waited" -lt 20 ]; do
  sleep 0.05
  waited=$((waited + 1))
done
check "executes shell command" grep -qx "ran-shell" "$tmp/shell.out"

: >"$HERDR_CALLS"
FZF_SELECT_MATCH="toggle reviewr" "$palette" >/dev/null 2>&1
check "invokes plugin_action via herdr CLI" grep -qx "plugin action invoke persiyanov.reviewr.toggle" "$HERDR_CALLS"

rm -f "$tmp/popup.out"
FZF_SELECT_MATCH="ran-popup" "$palette" >/dev/null 2>&1
check "executes popup command" grep -qx "ran-popup" "$tmp/popup.out"

real_fzf="$(nix build --no-link --print-out-paths --inputs-from "$repo_root" 'nixpkgs#fzf^out')/bin/fzf" || exit 1
fzf_args=()
while IFS= read -r arg; do fzf_args+=("$arg"); done <"$FZF_ARGS"
"$real_fzf" "${fzf_args[@]}" --filter "split vertically" <"$FZF_INPUT" >"$tmp/filtered"
check "typing a description filters to its row" grep -q "split pane vertically" "$tmp/filtered"
"$real_fzf" "${fzf_args[@]}" --filter "pane" <"$FZF_INPUT" >"$tmp/filtered"
check "filtering never lands on a category header" bash -c '! grep -q "^header" "$0"' "$tmp/filtered"
check "lists a built-in action with herdr's default key" perl -0777ne 'exit !/prefix\+v\e\[0m +split pane vertically/' "$FZF_INPUT"
check "lists a built-in action with the configured key" perl -0777ne 'exit !/prefix\+d\e\[0m +remove worktree/' "$FZF_INPUT"

export HERDR_SOCKET_PATH="$tmp/herdr.sock"
export HERDR_ACTIVE_WORKSPACE_ID=w1 HERDR_ACTIVE_TAB_ID=w1:t2 HERDR_ACTIVE_PANE_ID=w1:p2
export API_REQUESTS="$tmp/api.requests"
cat >"$tmp/server.py" <<'EOF'
import json, os, socket

results = {
    "tab.list": {"tabs": [{"tab_id": "w1:t1"}, {"tab_id": "w1:t2"}]},
    "pane.list": {
        "panes": [
            {"pane_id": "w1:p1", "tab_id": "w1:t2"},
            {"pane_id": "w1:p2", "tab_id": "w1:t2"},
            {"pane_id": "w1:p9", "tab_id": "w1:t1"},
        ]
    },
}
server = socket.socket(socket.AF_UNIX)
server.bind(os.environ["HERDR_SOCKET_PATH"])
server.listen()
while True:
    stream = server.accept()[0].makefile("rw")
    request = json.loads(stream.readline())
    with open(os.environ["API_REQUESTS"], "a") as log:
        log.write(json.dumps([request["method"], request["params"]], sort_keys=True) + "\n")
    if request["method"] == "pane.zoom":
        reply = {"error": {"message": "zoom refused"}}
    else:
        reply = {"result": results.get(request["method"], {})}
    stream.write(json.dumps(reply) + "\n")
    stream.flush()
EOF
python3 "$tmp/server.py" &
server_pid=$!
trap 'kill "$server_pid"; rm -rf "$tmp"' EXIT
waited=0
while [ ! -S "$HERDR_SOCKET_PATH" ] && [ "$waited" -lt 100 ]; do
  sleep 0.05
  waited=$((waited + 1))
done

run_builtin() {
  : >"$API_REQUESTS"
  printf '%s\n' "$2" | FZF_SELECT_MATCH="$1" "$palette" >"$tmp/out" 2>&1
}

run_builtin "split pane vertically" ""
check "split targets the pane the popup was opened from" grep -qxF '["pane.split", {"direction": "right", "focus": true, "target_pane_id": "w1:p2"}]' "$API_REQUESTS"
run_builtin "next tab" ""
check "next tab wraps to the first tab" grep -qxF '["tab.focus", {"tab_id": "w1:t1"}]' "$API_REQUESTS"
run_builtin "next pane" ""
check "next pane wraps within the current tab" grep -qxF '["pane.focus", {"pane_id": "w1:p1"}]' "$API_REQUESTS"
run_builtin "rename tab" "build"
check "rename sends the typed name" grep -qxF '["tab.rename", {"label": "build", "tab_id": "w1:t2"}]' "$API_REQUESTS"
run_builtin "rename tab" ""
check "an empty name cancels the rename" [ ! -s "$API_REQUESTS" ]
run_builtin "close workspace" ""
check "closing needs an explicit y, because one row off in a filtered list is an easier mistake than a wrong chord" [ ! -s "$API_REQUESTS" ]
run_builtin "close workspace" "y"
check "closing proceeds on y" grep -qxF '["workspace.close", {"workspace_id": "w1"}]' "$API_REQUESTS"
run_builtin "zoom pane" ""
check "shows the API error" grep -q "zoom refused" "$tmp/out"

if [ "$failures" -eq 0 ]; then
  echo "all passed"
else
  echo "$failures failed"
  exit 1
fi
