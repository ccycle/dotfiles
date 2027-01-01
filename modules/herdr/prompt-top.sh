#!/usr/bin/env bash
set -euo pipefail
trap 'exit 0' INT
herdr=${HERDR_BIN_PATH:?run from a herdr keybinding, which sets HERDR_BIN_PATH; PATH is not used because the keybinding shell inherits whatever environment the herdr server started in}
unsent="${XDG_STATE_HOME:-$HOME/.local/state}/herdr/prompt-top-unsent"

if [[ ${1-} == --deliver ]]; then
  file=$2
  fail() {
    echo "$1" >>"$file.log"
    mv "$file" "$file.failed"
    "$herdr" notification show "Prompt not sent to top" --body "$1 (text kept in $file.failed)" --sound request
    exit 1
  }
  pane=$("$(dirname "$0")/open-top.sh" --background 2>"$file.log") || {
    [[ -n $pane ]] && grep -q '"agent_not_ready"' "$file.log" || fail "could not start a new top agent"
    {
      "$herdr" pane read "$pane" --source detection --lines 40
      "$herdr" agent explain "$pane"
    } >>"$file.log" 2>&1 || true
    "$herdr" agent wait "$pane" --until idle --timeout 300000 >>"$file.log" 2>&1 || fail "new top agent in $pane did not become ready"
  }
  out=$("$herdr" agent prompt "$pane" "$(<"$file")" 2>&1) || fail "$out"
  rm "$file"
  grep -q '"agent_not_ready"' "$file.log" || rm "$file.log"
  exit 0
fi

echo "Send to top: Enter sends, Alt-Enter new line, Esc/Ctrl-C cancels"
bind 'set keyseq-timeout 100' 2>/dev/null
bind '"\e": "\C-a\C-k\C-d"' 2>/dev/null
bind '"\C-j": "\C-v\C-j"' 2>/dev/null
bind '"\e\C-m": "\C-v\C-j"' 2>/dev/null
bind -x '"\C-x\C-s": text=$READLINE_LINE' 2>/dev/null
bind '"\C-x\C-a": accept-line' 2>/dev/null
bind '"\C-m": "\C-x\C-s\C-x\C-a"' 2>/dev/null
mkdir -p "$unsent"
stranded() {
  local file
  for file in "$unsent"/prompt.??????; do
    [[ -e $file ]] && ! pgrep -f -- "--deliver $file" >/dev/null && return
  done
  return 1
}
if compgen -G "$unsent/*.failed" >/dev/null || stranded; then echo "Unsent prompts are kept in $unsent"; fi
text=
IFS= read -r -e -p "> " _ || exit 0
[[ $text =~ [^[:space:]] ]] || exit 0

file=$(mktemp "$unsent/prompt.XXXXXX")
printf '%s\n' "$text" >"$file"
trap '' HUP
lockf -k "$unsent/.lock" "$0" --deliver "$file" </dev/null >/dev/null 2>&1 &
