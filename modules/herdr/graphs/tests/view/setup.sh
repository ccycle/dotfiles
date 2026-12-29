#!/usr/bin/env bash
set -euo pipefail

graphs_dir="$(cd "$(dirname "$0")/../.." && pwd)"
herdr_dir="$(cd "$graphs_dir/.." && pwd)"
root="$(cd "$(mktemp -d /tmp/hg.XXXXXX)" && pwd -P)"

cargo build --manifest-path "$graphs_dir/Cargo.toml" --target-dir "$graphs_dir/target" --quiet
bin="$graphs_dir/target/debug/herdr-graphs"

mkdir -p "$root/xdg/herdr/plugins/config/herdr-graphs" "$root/plugin/bin" "$root/state"
cp "$herdr_dir/config.toml" "$root/xdg/herdr/config.toml"
cp "$graphs_dir/plugin/herdr-plugin.toml" "$root/plugin/herdr-plugin.toml"
cp "$graphs_dir/config.toml" "$root/xdg/herdr/plugins/config/herdr-graphs/config.toml"
ln -s "$bin" "$root/plugin/bin/herdr-graphs"

git init -q -b main "$root/repo"
git -C "$root/repo" -c user.name=demo -c user.email=demo@example.invalid -c commit.gpgsign=false commit -q --allow-empty -m init

export XDG_STATE_HOME="$root/state"
blocked="$("$bin" task add --by agent --title "Fix the login redirect" --done-when "login e2e passes" --branch demo-blocked)"
"$bin" ask open --task "$blocked" "Which callback URL should prod use?" >/dev/null
"$bin" observe status --task "$blocked" --pane w99:p1 blocked >/dev/null
working="$("$bin" task add --by agent --title "Bump flake inputs" --done-when "all profiles build" --branch demo-working)"
"$bin" observe status --task "$working" --pane w98:p1 working >/dev/null

printf 'export GRAPHS_DEMO_ROOT=%q\n' "$root"
printf 'export GRAPHS_DEMO_REPO=%q\n' "$root/repo"
printf 'export XDG_CONFIG_HOME=%q\n' "$root/xdg"
printf 'export XDG_STATE_HOME=%q\n' "$root/state"
printf 'export HERDR_CONFIG_PATH=%q\n' "$root/xdg/herdr/config.toml"
