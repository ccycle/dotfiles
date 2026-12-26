#!/usr/bin/env bash
set -euo pipefail

attachments_dir="$(cd "$(dirname "$0")/../../.." && pwd)"
herdr_dir="$(cd "$attachments_dir/.." && pwd)"
root="$(mktemp -d)"

if [ -n "${HERDR_ATTACHMENTS_BIN:-}" ]; then
  bin="$HERDR_ATTACHMENTS_BIN"
else
  cargo build --manifest-path "$attachments_dir/Cargo.toml" --target-dir "$attachments_dir/target" --quiet
  bin="$attachments_dir/target/debug/herdr-attachments"
fi

mkdir -p "$root/xdg/herdr/plugins/config/herdr-attachments" "$root/plugin/bin" "$root/bin" "$root/state"
cp "$herdr_dir/config.toml" "$root/xdg/herdr/config.toml"
cp "$attachments_dir/plugin/herdr-plugin.toml" "$root/plugin/herdr-plugin.toml"
ln -s "$bin" "$root/plugin/bin/herdr-attachments"
cat >"$root/xdg/herdr/plugins/config/herdr-attachments/config.toml" <<'EOF'
[sync]
on_focus = true
ttl_seconds = 300
show_progress = true

[picker]
default_mode = "current"

[forges."github.com"]
cli = "gh"
EOF

cat >"$root/bin/gh" <<'EOF'
#!/usr/bin/env bash
sleep "${GH_DELAY_SECS:-0}"
cat "$PR_FIXTURE"
EOF
chmod +x "$root/bin/gh"

repo="$root/repo"
git init -q -b main "$repo"
git -C "$repo" -c user.name=demo -c user.email=demo@example.invalid -c commit.gpgsign=false commit -q --allow-empty -m init
git -C "$repo" remote add origin https://github.com/demo/repo.git

printf 'export FOCUS_DEMO_ROOT=%q\n' "$root"
printf 'export XDG_CONFIG_HOME=%q\n' "$root/xdg"
printf 'export HERDR_CONFIG_PATH=%q\n' "$root/xdg/herdr/config.toml"
printf 'export HERDR_ATTACHMENTS_STATE_DIR=%q\n' "$root/state"
printf 'export HERDR_PLUGIN_CONFIG_DIR=%q\n' "$root/xdg/herdr/plugins/config/herdr-attachments"
printf 'export PR_FIXTURE=%q\n' "$root/pr.json"
printf 'export PATH=%q:"$PATH"\n' "$root/bin"
