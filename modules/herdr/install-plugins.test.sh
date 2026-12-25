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

mkdir -p "$tmp/bin" "$tmp/home/.config/herdr/attachments-plugin"
: >"$tmp/home/.config/herdr/attachments-plugin/herdr-plugin.toml"
cat >"$tmp/bin/herdr" <<'EOF'
#!/bin/sh
echo "$*" >>"$CALLS"
case "$1 $2" in
"plugin list") printf '%s\n' $INSTALLED | jq -Rn '{result: {plugins: [inputs | {plugin_id: ., source: {kind: "remote"}}]}}' ;;
"plugin install") [ "$FAIL_INSTALL" = 1 ] && exit 1 ;;
esac
exit 0
EOF
chmod +x "$tmp/bin/herdr"
export PATH="$tmp/bin:$PATH" HOME="$tmp/home" CALLS="$tmp/calls"

all_ids="persiyanov.reviewr herdr-file-viewer herdr-omni herdr.auto-title worktreeinclude herdr-attachments"

activate() {
  export INSTALLED="$1" FAIL_INSTALL="$2"
  : >"$CALLS"
  status=0
  out=$(bash "$here/install-plugins.sh" --activation 2>&1) || status=$?
}

no_network_calls() { ! grep -Eq '^plugin (install|update) ' "$CALLS"; }
activate "$all_ids" 0
check "activation never installs or updates a registered plugin: that would make every deploy depend on GitHub and upstream build scripts, so upgrades stay manual via herdr-install-plugins" no_network_calls

activate "" 1
check "activation exits 0 when an install fails, so a GitHub outage cannot abort the deploy" [ "$status" -eq 0 ]
check "activation warns when an install fails" grep -q 'Warning: failed' <<<"$out"

activate "" 0
check "herdr.auto-title installs at its stable ref: the default branch builds from source and needs a Go toolchain, and herdr plugin update stays on the installed ref" \
  grep -qx 'plugin install kryptamine/herdr-auto-title --ref stable -y' "$CALLS"
check "devswha.ovis is not installed: nothing in this repository uses it and it overlaps with Tailscale SSH" \
  bash -c '! grep -q ovis "$0"' "$CALLS"

exit "$failures"
