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

mkdir -p "$tmp/bin"
cat >"$tmp/bin/herdr" <<'EOF'
#!/bin/sh
dir="$ANTIGRAVITY_CLI_CONFIG_DIR"
case "$*" in
"integration status")
  if [ -f "$dir/hooks/herdr-agent-state.sh" ]; then
    echo "antigravity-cli: current (v4) ($dir/hooks/herdr-agent-state.sh)"
  else
    echo "antigravity-cli: not installed ($dir/hooks/herdr-agent-state.sh)"
  fi
  ;;
"integration install antigravity-cli")
  echo install >>"$CALLS"
  [ "$FAIL_INSTALL" = 1 ] && exit 1
  [ -d "$dir" ] || { echo "antigravity cli config directory not found at $dir" >&2; exit 1; }
  mkdir -p "$dir/hooks" && : >"$dir/hooks/herdr-agent-state.sh"
  printf '{"herdr":{"PreInvocation":[{"command":"bash '\''%s'\'' session","type":"command"}]}}' \
    "$dir/hooks/herdr-agent-state.sh" >"$dir/hooks.json"
  ;;
*) exit 1 ;;
esac
EOF
chmod +x "$tmp/bin/herdr"

run_in_fresh_home() {
  home="$tmp/home-$1"
  config="$home/.gemini/config"
  export CALLS="$home.calls" FAIL_INSTALL="${2:-0}"
  mkdir -p "$home"
  : >"$CALLS"
}

install_called() { [ "$(cat "$CALLS")" = install ]; }
install_skipped() { [ ! -s "$CALLS" ]; }
run() { HOME="$home" bash "$here/install-antigravity-integration.sh" "$tmp/bin/herdr" "$config" >"$home.out"; }

missing_config_dir_installs() {
  run_in_fresh_home missing
  run && install_called && [ -d "$config" ] &&
    jq -e '.herdr.PreInvocation[0].command | contains("'"$config"'")' "$config/hooks.json" >/dev/null
}
check "missing config dir and hooks.json -> creates dir and installs" missing_config_dir_installs

stale_path_reinstalls() {
  run_in_fresh_home stale
  mkdir -p "$config/hooks" && : >"$config/hooks/herdr-agent-state.sh"
  echo '{"herdr":{"PreInvocation":[{"command":"bash '\''/Users/other/.gemini/config/hooks/herdr-agent-state.sh'\'' session"}]}}' >"$config/hooks.json"
  run && install_called
}
check "current hook script but stale /Users/other path in hooks.json -> reinstalls" stale_path_reinstalls

invalid_json_reinstalls() {
  run_in_fresh_home invalid
  mkdir -p "$config/hooks" && : >"$config/hooks/herdr-agent-state.sh"
  echo '{broken' >"$config/hooks.json"
  run && install_called
}
check "invalid hooks.json -> reinstalls" invalid_json_reinstalls

matching_path_skips() {
  run_in_fresh_home current
  mkdir -p "$config"
  run && : >"$CALLS" && run && install_skipped && grep -q 'already up to date' "$home.out"
}
check "current hook script and hooks.json pointing at it -> skips install" matching_path_skips

install_failure_warns_without_failing() {
  run_in_fresh_home failing 1
  run && install_called && grep -q 'Warning: install failed' "$home.out"
}
check "install failure warns and exits 0" install_failure_warns_without_failing

exit "$failures"
