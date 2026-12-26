#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(git -C "$SUITE_DIR" rev-parse --show-toplevel)"
ATTACHMENTS_DIR="$REPO_ROOT/modules/herdr/attachments"
cargo build --manifest-path "$ATTACHMENTS_DIR/Cargo.toml" --target-dir "$ATTACHMENTS_DIR/target" --quiet
HANDLER="$ATTACHMENTS_DIR/target/debug/herdr-attachments"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

cat >"$scratch/herdr" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$STUB_LOG"
if [ "$1 $2" = "workspace list" ]; then
  printf '%s' '{"result":{"workspaces":[{"workspace_id":"w1","label":"top"},{"workspace_id":"w2","label":"dup"},{"workspace_id":"w3","label":"dup"}]}}'
fi
STUB
chmod +x "$scratch/herdr"

run() {
  : >"$scratch/log"
  HERDR_BIN_PATH="$scratch/herdr" STUB_LOG="$scratch/log" HERDR_PLUGIN_CLICKED_URL="$1" "$HANDLER" plugin-open-link 2>/dev/null
}

expect() {
  local url="$1" want_rc="$2" want_calls="$3" rc=0
  run "$url" || rc=$?
  local calls
  calls=$(grep -v '^workspace list$' "$scratch/log" || true)
  if [ "$rc" != "$want_rc" ] || [ "$calls" != "$want_calls" ]; then
    printf 'FAIL %q: rc=%s (want %s), herdr calls=%q (want %q)\n' "$url" "$rc" "$want_rc" "$calls" "$want_calls" >&2
    exit 1
  fi
  printf 'ok %q\n' "$url"
}

expect 'herdr://workspace/top' 0 'workspace focus w1'
expect 'http://herdr.invalid/workspace/top' 0 'workspace focus w1'
expect 'https://herdr.invalid/workspace/top' 0 'workspace focus w1'
expect 'herdr://agent/claude' 0 'agent focus claude'
expect 'http://herdr.invalid/agent/claude' 0 'agent focus claude'
expect 'herdr://workspace/missing' 2 ''
expect 'herdr://workspace/dup' 3 ''

for bad in \
  'herdr://workspace/top;touch /tmp/pwned' \
  'herdr://workspace/$(id)' \
  'herdr://workspace/`id`' \
  $'herdr://workspace/top\nherdr://workspace/top' \
  'herdr://workspace/top extra' \
  'herdr://workspace/top/../x' \
  'herdr://workspace/' \
  "herdr://workspace/$(printf 'a%.0s' {1..65})" \
  'herdr://agent/-h' \
  'herdr://agent/Claude' \
  'herdr://pane/p1' \
  'herdr://workspace/top?x=1' \
  'http://herdr.invalid.evil.example/workspace/top' \
  'http://evil.example/herdr.invalid/workspace/top' \
  'https://herdr.invalid@evil.example/workspace/top' \
  'file:///etc/passwd'; do
  expect "$bad" 64 ''
done

expect '' 1 ''
