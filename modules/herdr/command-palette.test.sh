#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
palette="$here/command-palette.py"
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
echo "$*" >>"$HERDR_CALLS"
EOF
chmod +x "$tmp/bin/herdr"

export PATH="$tmp/bin:$PATH"
export HOME="$tmp/home"
export FZF_ARGS="$tmp/fzf.args"
export FZF_INPUT="$tmp/fzf.input"
export HERDR_CALLS="$tmp/herdr.calls"
export COLUMNS=200
unset HERDR_CONFIG_PATH HERDR_BIN_PATH

check "fails when config.toml is missing" bash -c '! "$0" >/dev/null 2>&1' "$palette"

cat >"$tmp/test-config.toml" <<EOF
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
command = "\$HOME/.config/herdr/scripts/command-palette.py"
EOF

export HERDR_CONFIG_PATH="$tmp/test-config.toml"

FZF_EXIT=130 "$palette" >/dev/null 2>&1
check "exits 0 when fzf is cancelled" [ "$?" -eq 0 ]
check "excludes command-palette.py from fzf list" bash -c '! grep -q "command palette" "$0"' "$FZF_INPUT"
check "formats key array with slash separator" grep -q "ctrl+shift+left / prefix+left" "$FZF_INPUT"
check "uses command text fallback when description is omitted" grep -q "ran-popup" "$FZF_INPUT"

check "wide layout puts key and description on one aligned line" perl -0777ne 'exit !/prefix\+ctrl\+r\e\[0m {2,}toggle reviewr/' "$FZF_INPUT"

COLUMNS=30 FZF_EXIT=130 "$palette" >/dev/null 2>&1
check "narrow layout puts the description indented under the key" perl -0777ne 'exit !/prefix\+ctrl\+r\e\[0m\n    toggle reviewr/' "$FZF_INPUT"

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
FZF_SELECT_MATCH="prefix+m" "$palette" >/dev/null 2>&1
check "executes popup command" grep -qx "ran-popup" "$tmp/popup.out"

if [ "$failures" -eq 0 ]; then
  echo "all passed"
else
  echo "$failures failed"
  exit 1
fi
