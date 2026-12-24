#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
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

mkdir -p "$tmp/bin"
cat >"$tmp/bin/herdr" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
state="${FAKE_HERDR_STATE:?}"
touch "$state"

case "${1:-} ${2:-}" in
"plugin list")
  jq -n --slurpfile items "$state" '{id:"cli:plugin",result:{plugins:$items,type:"plugin_list"}}'
  ;;
"plugin link")
  dir="$3"
  manifest="$dir/herdr-plugin.toml"
  [ -f "$manifest" ] || exit 1
  id="$(sed -n 's/^id = "\(.*\)"/\1/p' "$manifest" | head -n 1)"
  jq -c --arg id "$id" 'select(.plugin_id != $id)' "$state" >"$state.tmp" || true
  jq -n -c --arg id "$id" --arg m "$manifest" --arg r "$dir" \
    '{plugin_id:$id,manifest_path:$m,plugin_root:$r,source:{kind:"local"},enabled:true}' >>"$state.tmp"
  mv "$state.tmp" "$state"
  echo "linked $id" >>"${FAKE_HERDR_LOG:?}"
  ;;
"plugin uninstall")
  id="$3"
  jq -c --arg id "$id" 'select(.plugin_id != $id)' "$state" >"$state.tmp" || true
  mv "$state.tmp" "$state"
  echo "uninstalled $id" >>"${FAKE_HERDR_LOG:?}"
  ;;
*)
  echo "unexpected call: $*" >&2
  exit 1
  ;;
esac
EOF
chmod +x "$tmp/bin/herdr"

setup_case() {
  case_dir="$tmp/case-$1"
  home="$case_dir/home"
  mkdir -p "$home"
  export FAKE_HERDR_STATE="$case_dir/state.jsonl"
  export FAKE_HERDR_LOG="$case_dir/calls.log"
  : >"$FAKE_HERDR_STATE"
  : >"$FAKE_HERDR_LOG"
  cat >"$case_dir/plugins.json" <<'EOF'
{
  "local": [
    {
      "id": "herdr-attachments",
      "dir": ".config/herdr/attachments-plugin"
    }
  ],
  "github": []
}
EOF
}

run_sync() {
  HOME="$home" bash "$here/sync-local-plugins.sh" "$tmp/bin/herdr" "$case_dir/plugins.json" >"$case_dir/out" 2>&1
}

links_missing_declared_local() {
  setup_case link-missing
  mkdir -p "$home/.config/herdr/attachments-plugin"
  printf 'id = "herdr-attachments"\n' >"$home/.config/herdr/attachments-plugin/herdr-plugin.toml"
  run_sync &&
    grep -qx 'linked herdr-attachments' "$FAKE_HERDR_LOG" &&
    jq -e 'select(.plugin_id == "herdr-attachments")' "$FAKE_HERDR_STATE" >/dev/null
}
check "links missing declared local plugin" links_missing_declared_local

prunes_stale_local_plugin() {
  setup_case prune-stale
  mkdir -p "$home/.config/herdr/attachments-plugin"
  printf 'id = "herdr-attachments"\n' >"$home/.config/herdr/attachments-plugin/herdr-plugin.toml"
  jq -n -c --arg m "$home/removed/herdr-plugin.toml" \
    '{plugin_id:"ccycle.links",manifest_path:$m,plugin_root:"",source:{kind:"local"},enabled:true}' >>"$FAKE_HERDR_STATE"
  run_sync &&
    grep -qx 'uninstalled ccycle.links' "$FAKE_HERDR_LOG" &&
    ! jq -e 'select(.plugin_id == "ccycle.links")' "$FAKE_HERDR_STATE" >/dev/null &&
    jq -e 'select(.plugin_id == "herdr-attachments")' "$FAKE_HERDR_STATE" >/dev/null
}
check "prunes stale undeclared local plugin with missing manifest" prunes_stale_local_plugin

warns_on_live_undeclared_local_plugin() {
  setup_case keep-live-undeclared
  mkdir -p "$home/.config/herdr/attachments-plugin" "$home/dev-plugin"
  printf 'id = "herdr-attachments"\n' >"$home/.config/herdr/attachments-plugin/herdr-plugin.toml"
  printf 'id = "dev.scratch"\n' >"$home/dev-plugin/herdr-plugin.toml"
  jq -n -c --arg m "$home/dev-plugin/herdr-plugin.toml" \
    '{plugin_id:"dev.scratch",manifest_path:$m,plugin_root:"",source:{kind:"local"},enabled:true}' >>"$FAKE_HERDR_STATE"
  run_sync &&
    ! grep -q 'uninstalled dev.scratch' "$FAKE_HERDR_LOG" &&
    grep -q 'Warning: undeclared local plugin dev.scratch' "$case_dir/out" &&
    jq -e 'select(.plugin_id == "dev.scratch")' "$FAKE_HERDR_STATE" >/dev/null
}
check "keeps live undeclared local plugin and warns" warns_on_live_undeclared_local_plugin

fails_when_declared_manifest_missing() {
  setup_case missing-manifest
  ! run_sync &&
    grep -q 'herdr-plugin.toml is missing' "$case_dir/out"
}
check "fails loudly when declared local manifest is missing" fails_when_declared_manifest_missing

exit "$failures"
