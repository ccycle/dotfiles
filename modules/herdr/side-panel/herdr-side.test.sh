#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo_root="$(git -C "$here" rev-parse --show-toplevel)"
if [ -z "${HERDR_SIDE_TEST_SHELL:-}" ]; then
  attachments=$(nix build --no-link --print-out-paths --impure --expr "
    let f = builtins.getFlake \"git+file://$repo_root\"; s = builtins.currentSystem; p = f.inputs.nixpkgs.legacyPackages.\${s};
    in p.callPackage $repo_root/modules/herdr/attachments/drv.nix { herdrPackage = f.inputs.herdr.packages.\${s}.default; }") || exit 1
  PATH="$attachments/bin:$PATH" HERDR_SIDE_TEST_SHELL=1 exec nix shell --inputs-from "$repo_root" herdr nixpkgs#fzf nixpkgs#jq -c bash "$0"
fi

home=$(mktemp -d /private/tmp/hs-XXXXXX)
session=${home##*/}
failures=0
export HOME=$home XDG_CONFIG_HOME=$home/.config XDG_STATE_HOME=$home/.state HERDR_SESSION=$session
export SHELL=/bin/sh TERM=xterm-256color LANG=en_US.UTF-8
unset HERDR_ENV HERDR_WORKSPACE_ID HERDR_TAB_ID HERDR_PANE_ID HERDR_SOCKET_PATH
cleanup() {
  herdr server stop >/dev/null 2>&1
  rm -rf "$home"
}
trap cleanup EXIT

check() {
  local name=$1
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

mkdir -p "$home/bin" "$home/stub" "$XDG_CONFIG_HOME/herdr/plugins/config/herdr-attachments"
cp "$repo_root/modules/herdr/attachments/config.toml" "$XDG_CONFIG_HOME/herdr/plugins/config/herdr-attachments/"
cp "$(readlink -f "$(command -v bash)")" "$home/bin/claude"
printf 'printf "\\033[2J\\033[H❯ "; while IFS= read -r l; do printf "%%s\\n" "$l" >>"$1"; done\n' >"$home/fake.sh"
printf "export PATH='%s'\n" "$PATH" >"$home/.profile"
cat >"$home/stub/fzf" <<'EOF'
#!/bin/sh
tee "$HOME/fzf.in" | grep -m1 "	$FZF_PICK	"
EOF
chmod +x "$home/stub/fzf"

(cd "$home" && exec herdr server >"$home/server.log" 2>&1) &
for _ in $(seq 50); do
  herdr workspace list >/dev/null 2>&1 && break
  /bin/sleep 0.1
done

agent_in() {
  local pane
  pane=$(herdr workspace create --cwd "$home" --label "$1" --no-focus | jq -r .result.root_pane.pane_id)
  herdr pane run "$pane" "$home/bin/claude $home/fake.sh $home/$1.received" >/dev/null
}
agent_in alpha
agent_in beta
for _ in $(seq 100); do
  [ "$(herdr agent list | jq '.result.agents | length')" = 2 ] && break
  /bin/sleep 0.1
done
alpha=$(herdr workspace list | jq -r '.result.workspaces[] | select(.label == "alpha") | .workspace_id')
herdr-attachments add --workspace "$alpha" https://forge.test/o/r/pulls/7 --kind pr --title t >/dev/null

side() {
  local text=$1
  shift
  (
    /bin/sleep 3
    printf '%s\r' "$text"
    /bin/sleep 2
  ) |
    PATH="$home/stub:$PATH" script -q /dev/null bash -c 'stty rows 40 cols 120; exec bash "$0" "$@"' "$here/herdr-side.sh" "$@" >"$home/side.out" 2>&1 &
  local pid=$!
  for _ in $(seq 100); do
    grep -qs "$text" "$home/alpha.received" "$home/beta.received" && break
    /bin/sleep 0.1
  done
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
}

side hello-alpha https://forge.test/o/r/pulls/7/files
check "attached URL attaches to its workspace's agent" grep -q hello-alpha "$home/alpha.received"
check "the other workspace's agent got nothing" test ! -s "$home/beta.received"
check "one candidate skips the chooser" test ! -e "$home/fzf.in"

hostile="https://x.test/?q=\$(touch $home/pwned);\`touch $home/pwned\`"
FZF_PICK=beta side hello-beta "$hostile"
check "unattached URL falls back to the chooser with every agent" test "$(wc -l <"$home/fzf.in")" -eq 2
check "the chosen agent is attached" grep -q hello-beta "$home/beta.received"
check "the URL is not run by a shell" test ! -e "$home/pwned"

mkdir "$home/nofzf"
for tool in herdr herdr-attachments jq; do ln -s "$(command -v "$tool")" "$home/nofzf/$tool"; done
PATH="$home/nofzf" "$(command -v bash)" "$here/herdr-side.sh" https://forge.test >"$home/missing.out" 2>&1
status=$?
check "a missing tool exits 127 and names it" test "$status" -eq 127 -a "$(cat "$home/missing.out")" = "herdr-side: required command 'fzf' is not on PATH"

[ "$failures" -eq 0 ] || {
  cat "$home/side.out" "$home/server.log"
  herdr agent list
  exit 1
}
