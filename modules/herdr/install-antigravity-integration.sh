#!/usr/bin/env bash
set -uo pipefail

usage="usage: install-antigravity-integration.sh <herdr-binary> <antigravity-config-dir>"
herdr="${1:?$usage}"
config_dir="${2:?$usage}"
export ANTIGRAVITY_CLI_CONFIG_DIR="$config_dir"
tag="[herdr-antigravity-integration-install]"
hook="$config_dir/hooks/herdr-agent-state.sh"

hook_script_is_current() {
  "$herdr" integration status 2>/dev/null | grep -q "^antigravity-cli: current"
}

hooks_json_runs_live_hook() {
  [ -f "$hook" ] &&
    jq -e --arg quoted "'$hook'" \
      'any(.herdr.PreInvocation[]?.command; contains($quoted))' \
      "$config_dir/hooks.json" >/dev/null 2>&1
}

if hook_script_is_current && hooks_json_runs_live_hook; then
  echo "$tag already up to date, skipping"
  exit 0
fi

echo "$tag installing antigravity-cli integration into $config_dir"
mkdir -p "$config_dir"
if "$herdr" integration install antigravity-cli; then
  echo "$tag install succeeded"
else
  echo "$tag Warning: install failed. Run 'herdr integration install antigravity-cli' manually."
fi
