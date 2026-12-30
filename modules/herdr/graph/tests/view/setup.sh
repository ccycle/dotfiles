#!/usr/bin/env bash
set -euo pipefail

graph_dir="$(cd "$(dirname "$0")/../.." && pwd)"
herdr_dir="$(cd "$graph_dir/.." && pwd)"
root="$(cd "$(mktemp -d /tmp/hg.XXXXXX)" && pwd -P)"

cargo build --manifest-path "$graph_dir/Cargo.toml" --target-dir "$graph_dir/target" --quiet
bin="$graph_dir/target/debug/herdr-graph"

mkdir -p "$root/xdg/herdr/plugins/config/herdr-graph" "$root/plugin/bin" "$root/state"
cp "$herdr_dir/config.toml" "$root/xdg/herdr/config.toml"
cp "$graph_dir/plugin/herdr-plugin.toml" "$root/plugin/herdr-plugin.toml"
cp "$graph_dir/config.toml" "$root/xdg/herdr/plugins/config/herdr-graph/config.toml"
ln -s "$bin" "$root/plugin/bin/herdr-graph"

git init -q -b main "$root/repo"
git -C "$root/repo" -c user.name=demo -c user.email=demo@example.invalid -c commit.gpgsign=false commit -q --allow-empty -m init

export XDG_STATE_HOME="$root/state"
blocked="$(env -u HERDR_PANE_ID "$bin" issue add --title "Fix the login redirect" --criterion "login e2e passes" --branch demo-blocked)"
"$bin" ask open --issue "$blocked" "Which callback URL should prod use?" >/dev/null
"$bin" observe status --issue "$blocked" --pane w99:p1 blocked >/dev/null
working="$(env -u HERDR_PANE_ID "$bin" issue add --title "Bump flake inputs" --criterion "all profiles build on every supported system after the inputs are bumped" --criterion "更新後もすべてのプロファイルがビルドでき、ログイン画面の表示が崩れていないことを確認する" --branch demo-working)"
"$bin" observe status --issue "$working" --pane w98:p1 working >/dev/null

printf 'export GRAPH_DEMO_ROOT=%q\n' "$root"
printf 'export GRAPH_DEMO_REPO=%q\n' "$root/repo"
printf 'export XDG_CONFIG_HOME=%q\n' "$root/xdg"
printf 'export XDG_STATE_HOME=%q\n' "$root/state"
printf 'export HERDR_CONFIG_PATH=%q\n' "$root/xdg/herdr/config.toml"
