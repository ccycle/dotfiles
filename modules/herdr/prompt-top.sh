#!/usr/bin/env bash
set -euo pipefail
trap 'exit 0' INT
state="${XDG_STATE_HOME:-$HOME/.local/state}/herdr"
drafts="$state/prompt-top-drafts"
typing="$drafts.typing"
unsent="$state/prompt-top-unsent"

if [[ ${1-} == --deliver ]]; then
  file=$2
  fail() {
    echo "$1" >>"$file.log"
    mv "$file" "$file.failed"
    herdr notification show "Prompt not sent to top" --body "$1 (text kept in $file.failed)" --sound request
    exit 1
  }
  pane=$("$(dirname "$0")/open-top.sh" --background 2>"$file.log") || fail "could not start a new top agent"
  out=$(herdr agent prompt "$pane" "$(<"$file")" 2>&1) || fail "$out"
  rm "$file" "$file.log"
  exit 0
fi

mkdir -p "$unsent"
touch "$drafts"

current() { head -n 1 "$drafts"; }
others() { tail -n +2 "$drafts"; }
store() {
  printf '%s\n' "$@" | awk 'NR == 1 || /[^[:space:]]/' >"$drafts.tmp"
  mv "$drafts.tmp" "$drafts"
}
flush() {
  [[ -e $typing ]] || return 0
  store "$(<"$typing")" "$(others)"
  rm "$typing"
}

rule=$(printf '─%.0s' {1..300})
# Back cards first, so the draft Tab brings up sits right behind the front one.
cards() {
  local back=() line edge='' i shown
  while IFS= read -r line; do
    [[ -z $line ]] || back+=("$line")
  done <<<"$1"
  shown=$((${#back[@]} < 3 ? ${#back[@]} : 3))
  for ((i = shown - 1; i >= 0; i--)); do
    line=${back[i]}
    ((i < 2 || ${#back[@]} == shown)) || line="(+$((${#back[@]} - shown))) $line"
    printf '%s┌─ %s %s\n' "$edge" "$line" "$rule"
    edge+='│'
  done
  printf '%s┌%s\n' "$edge" "$rule"
}

flush
trap 'flush; exit 0' HUP
[[ $(current) =~ [^[:space:]] ]] || store "$(others)"

footer='Enter send  C-n new  Tab next  Esc close'
stranded() {
  local file
  for file in "$unsent"/prompt.??????; do
    ! pgrep -f -- "--deliver $file" >/dev/null && [[ -e $file ]] && return
  done
  return 1
}
if compgen -G "$unsent/*.failed" >/dev/null || stranded; then footer+=$'\n''Unsent prompts are kept in:'$'\n'"${unsent/#$HOME/\~}"; fi
while :; do
  status=0
  stack=$(cards "$(others)")
  front=${stack##*$'\n'}
  result=$(FZF_DEFAULT_OPTS='' FZF_DEFAULT_OPTS_FILE='' fzf \
    --disabled --reverse --no-info --no-separator --print-query --query="$(current)" --prompt=" ${front%%┌*}│> " \
    --header="$stack" --header-first --pointer='' --ellipsis='' \
    --footer="$footer" --footer-border=none \
    --expect=ctrl-n,tab --with-shell='bash -c' \
    --preview="printf '%s' {q}" --preview-window=down,wrap-word,border-top \
    --bind="change:execute-silent(printf '%s\\n' {q} >$(printf %q "$typing"))" </dev/null) || status=$?
  flush
  # 1 is fzf's "accepted with an empty list".
  ((status <= 1)) || exit 0

  { IFS= read -r text && IFS= read -r key; } <<<"$result"$'\n' || true
  rest=$(others)
  case $key in
  ctrl-n) store '' "$rest" "$text" ;;
  tab) [[ -z $rest ]] || store "$rest" "$text" ;;
  *)
    store "$text" "$rest"
    [[ $text =~ [^[:space:]] ]] || exit 0
    file=$(mktemp "$unsent/prompt.XXXXXX")
    printf '%s\n' "$text" >"$file"
    store "$rest"
    trap '' HUP
    lockf -k "$unsent/.lock" "$0" --deliver "$file" </dev/null >/dev/null 2>&1 &
    trap 'flush; exit 0' HUP
    [[ -n $rest ]] || exit 0
    ;;
  esac
done
