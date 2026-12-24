#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
dir="$work/.config/herdr/attachments-plugin"
mkdir -p "$dir" "$work/bin"
touch "$dir/herdr-plugin.toml"

cat >"$work/bin/herdr" <<'STUB'
#!/usr/bin/env bash
if [ "$2" = list ]; then
  jq -n --arg manifest "$MANIFEST" '{result: {plugins: (
    ["persiyanov.reviewr", "herdr-file-viewer", "herdr-omni", "herdr.auto-title", "worktreeinclude"]
    | map({plugin_id: ., source: {kind: "github"}})
    + [{plugin_id: "herdr-attachments", manifest_path: $manifest, source: {kind: "local"}}])}}'
else
  echo "$*" >>"$CALLS"
fi
STUB
chmod +x "$work/bin/herdr"

run() {
  : >"$work/calls"
  HOME="$work" PATH="$work/bin:$PATH" CALLS="$work/calls" MANIFEST="$1" \
    bash "$here/install-plugins.sh" --missing-only >/dev/null
}

run "$dir/herdr-plugin.toml"
if [ -s "$work/calls" ]; then
  echo "FAIL: a correct registration was touched: $(cat "$work/calls")" >&2
  exit 1
fi

run "$here/attachments/plugin/herdr-plugin.toml"
if [ "$(cat "$work/calls")" != "plugin link $dir" ]; then
  echo "FAIL: a stale manifest path was not re-linked: $(cat "$work/calls")" >&2
  exit 1
fi
echo "PASS"
