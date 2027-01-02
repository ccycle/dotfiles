#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <git-ref-that-still-has-the-python-hot-paths>   (e.g. c4ef0d12)" >&2
  exit 2
fi
base=$1
repo="$(git -C "$(dirname "${BASH_SOURCE[0]}")" rev-parse --show-toplevel)"
git -C "$repo" cat-file -e "$base:modules/claude/hooks/rm-rf-tmp-guard.py" 2>/dev/null || {
  echo "error: $base has no modules/claude/hooks/rm-rf-tmp-guard.py; pass a ref from before the Rust port" >&2
  exit 2
}

unset HERDR_ENV HERDR_WORKSPACE_ID HERDR_SOCKET_PATH HERDR_PANE_ID HERDR_CONFIG_PATH HERDR_BIN_PATH CURSOR_VERSION
work=$(cd "$(mktemp -d /tmp/hot-path-bench.XXXXXX)" && pwd -P)
trap 'kill "${responder:-}" 2>/dev/null || true; rm -rf "$work"' EXIT

tools=$(nix build --inputs-from "$repo" nixpkgs#hyperfine nixpkgs#cargo nixpkgs#rustc --no-link --print-out-paths |
  grep -v -- '-man$' | sed 's|$|/bin|' | paste -sd: -)
export PATH="$tools:$PATH"

old="$work/python"
mkdir -p "$old/hooks"
for f in rm-rf-tmp-guard.py git-discard-guard.py one-pr-guard.py top-workspace-guard.py block-secret-screen-reads.py \
  main-checkout-edit-guard.py register-new-pr.py agent-pre-tool-use.py closing-question-guard.py shell_text.py pr_command.py \
  protect-critical-files.sh herdr-agent-state.sh; do
  git -C "$repo" show "$base:modules/claude/hooks/$f" >"$old/hooks/$f"
done
chmod +x "$old"/hooks/*
git -C "$repo" show "$base:modules/herdr/command-palette.py" >"$old/command-palette.py"
git -C "$repo" show "$base:modules/herdr/focus-history/focus_history.py" >"$old/focus_history.py"

hooks_bin=$("$repo/modules/claude/hooks/build-bins.sh")
for crate in command-palette focus-history; do
  cargo build --release --quiet --manifest-path "$repo/modules/herdr/$crate/Cargo.toml"
done
palette_bin="$repo/modules/herdr/command-palette/target/release/herdr-command-palette"
focus_bin="$repo/modules/herdr/focus-history/target/release/herdr-focus-history"

export HOME="$work/home"
mkdir -p "$HOME/.herdr/worktrees" "$work/bin" "$work/inputs"
cwd="$work/repo"
git init -q "$cwd"
git -C "$cwd" -c user.name=b -c user.email=b@b -c commit.gpgsign=false commit -q --allow-empty -m init

nix shell --inputs-from "$repo" herdr -c herdr --default-config >"$work/default-config.toml"
cat >"$work/bin/fzf" <<'EOF'
#!/bin/sh
cat >/dev/null
exit 130
EOF
cat >"$work/bin/herdr" <<EOF
#!/bin/sh
case "\$*" in
--default-config) exec cat "$work/default-config.toml" ;;
"status server") echo "socket: $work/herdr.sock" ;;
*) exit 1 ;;
esac
EOF
chmod +x "$work/bin/fzf" "$work/bin/herdr"
python3 -c '
import socket, sys
server = socket.socket(socket.AF_UNIX)
server.bind(sys.argv[1])
server.listen(64)
reply = b"{\"id\":\"pane.list\",\"result\":{\"panes\":[{\"pane_id\":\"w1:p1\",\"focused\":true}]}}\n"
while True:
    connection = server.accept()[0]
    connection.makefile("rb").readline()
    connection.sendall(reply)
    connection.close()
' "$work/herdr.sock" &
responder=$!
while [ ! -S "$work/herdr.sock" ]; do /bin/sleep 0.02; done

payload() { jq -nc --arg c "$2" --arg d "$cwd" "$3" >"$work/inputs/$1"; }
bash_call='{tool_name:"Bash",tool_input:{command:$c},cwd:$d}'
payload bash-read 'git status && git log --oneline | head -5' "$bash_call"
payload bash-rm 'rm -rf /tmp/hot-path-bench-nothing' "$bash_call"
payload post-bash 'git status' '{tool_name:"Bash",tool_input:{command:$c},tool_response:{stdout:"",stderr:""},cwd:$d}'
payload edit "$cwd/notes.md" '{tool_name:"Edit",tool_input:{file_path:$c,old_string:"a",new_string:"b"},cwd:$d}'
payload agy-command 'git status' '{toolCall:{name:"run_command",args:{CommandLine:$c}},cwd:$d}'
payload session-start "$cwd" '{hook_event_name:"SessionStart",session_id:"s1",transcript_path:"/t.jsonl",source:"startup",cwd:$d}'
jq -nc 'range(2000) | if . % 2 == 0 then {type:"user",message:{role:"user",content:"step \(.)"}} else {type:"assistant",message:{role:"assistant",content:[{type:"text",text:("Ran the check and read its output. " * 12)}]}} end' >"$work/transcript.jsonl"
jq -nc --arg p "$work/transcript.jsonl" '{hook_event_name:"Stop",transcript_path:$p,stop_hook_active:false}' >"$work/inputs/stop"
: >"$work/inputs/empty"

export PATH="$work/bin:$PATH" HERDR_CONFIG_PATH="$repo/modules/herdr/config.toml" COLUMNS=200
cases=(
  "rm-rf-tmp-guard|bash-rm|python3 $old/hooks/rm-rf-tmp-guard.py|$hooks_bin/rm-rf-tmp-guard"
  "git-discard-guard|bash-read|python3 $old/hooks/git-discard-guard.py|$hooks_bin/git-discard-guard"
  "one-pr-guard|bash-read|python3 $old/hooks/one-pr-guard.py|$hooks_bin/one-pr-guard"
  "top-workspace-guard|bash-read|python3 $old/hooks/top-workspace-guard.py|$hooks_bin/top-workspace-guard"
  "block-secret-screen-reads|bash-read|python3 $old/hooks/block-secret-screen-reads.py|$hooks_bin/block-secret-screen-reads"
  "main-checkout-edit-guard|edit|python3 $old/hooks/main-checkout-edit-guard.py|$hooks_bin/main-checkout-edit-guard"
  "protect-critical-files|edit|$old/hooks/protect-critical-files.sh|$hooks_bin/protect-critical-files"
  "register-new-pr|post-bash|python3 $old/hooks/register-new-pr.py|$hooks_bin/register-new-pr"
  "agent-pre-tool-use|agy-command|python3 $old/hooks/agent-pre-tool-use.py antigravity|$hooks_bin/agent-pre-tool-use antigravity"
  "herdr-agent-state|session-start|bash $old/hooks/herdr-agent-state.sh session|$hooks_bin/herdr-agent-state session"
  "closing-question-guard (2000-line transcript)|stop|python3 $old/hooks/closing-question-guard.py|$hooks_bin/closing-question-guard"
  "command-palette (to fzf)|empty|python3 $old/command-palette.py|$palette_bin"
  "focus-history back|empty|python3 -I $old/focus_history.py back|$focus_bin back"
)

results="$work/results"
mkdir -p "$results"
for entry in "${cases[@]}"; do
  IFS='|' read -r name input python_cmd rust_cmd <<<"$entry"
  echo "benchmarking $name" >&2
  hyperfine -N --warmup 5 --min-runs 40 --input "$work/inputs/$input" --style none \
    --command-name python "$python_cmd" --command-name rust "$rust_cmd" \
    --export-json "$results/$name.json" >/dev/null
done

echo "Python hot paths from $base ($(python3 --version 2>&1)) vs Rust binaries from $(git -C "$repo" rev-parse --short HEAD); hyperfine mean ± σ, $(uname -sm)"
echo
echo "| hot path | Python (ms) | Rust (ms) | speedup |"
echo "|---|---:|---:|---:|"
for entry in "${cases[@]}"; do
  name=${entry%%|*}
  jq -r --arg n "$name" '
    (.results[] | select(.command == "python")) as $p | (.results[] | select(.command == "rust")) as $r |
    "| \($n) | \($p.mean * 1000 * 10 | round / 10) ± \($p.stddev * 1000 * 10 | round / 10) | \($r.mean * 1000 * 10 | round / 10) ± \($r.stddev * 1000 * 10 | round / 10) | \($p.mean / $r.mean * 10 | round / 10)x |"' \
    "$results/$name.json"
done
echo
echo "Baseline: $(hyperfine -N --warmup 5 --min-runs 40 --style none --export-json "$results/baseline.json" 'python3 -c pass' /usr/bin/true >/dev/null &&
  jq -r '[.results[] | "\(.command) \(.mean * 1000 * 10 | round / 10) ms"] | join(", ")' "$results/baseline.json")"
