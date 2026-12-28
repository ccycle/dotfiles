#!/usr/bin/env bash
set -euo pipefail

tape="${1:?usage: drive.sh <tape> <frame-out> <outer-herdr-dir>}"
frame="${2:?missing frame output path}"
outer="${3:?missing outer herdr directory}"
pane=""

outer_herdr() {
  env -u HERDR_CONFIG_PATH XDG_CONFIG_HOME="$outer" XDG_STATE_HOME="$outer/state" SHELL=/bin/sh herdr "$@"
}

screen() {
  outer_herdr pane read "$pane" --source visible
}

type_text() {
  outer_herdr pane send-text "$pane" "$1" >/dev/null
}

keys() {
  outer_herdr pane send-keys "$pane" "$@" >/dev/null
}

run_line() {
  outer_herdr pane run "$pane" "$1" >/dev/null
}

wait_screen() {
  local deadline=$((SECONDS + ${2:-15}))
  until screen | perl -CSDA -0777 -e '$re = shift; exit(<STDIN> =~ /$re/ ? 0 : 1)' -- "$1"; do
    [ "$SECONDS" -lt "$deadline" ] || {
      echo "FAIL: screen never matched /$1/; it was:" >&2
      screen >&2
      return 1
    }
    sleep 0.1
  done
}

settle() {
  local last="" now same=0
  for _ in $(seq 50); do
    now="$(screen)"
    if [ "$now" = "$last" ]; then
      same=$((same + 1))
      [ "$same" -lt 3 ] || return 0
    else
      same=0
    fi
    last="$now"
    sleep 0.2
  done
}

start() {
  mkdir -p "$outer/herdr"
  printf 'onboarding = false\n[server]\nheadless_cols = %d\nheadless_rows = %d\n' "$(($1 + 1))" "$2" >"$outer/herdr/config.toml"
  export -p >"$outer/env"
  outer_herdr server >"$outer/server.log" 2>&1 &
  for _ in $(seq 100); do
    outer_herdr workspace list >/dev/null 2>&1 && break
    sleep 0.1
  done
  pane="$(outer_herdr workspace create --cwd "$PWD" --label tape | jq -er .result.root_pane.pane_id)"
  run_line "exec env -i $(command -v bash) -c '. $outer/env && export TERM=xterm-256color PS1=\"> \" && clear && exec bash --noprofile --norc +o history'"
  wait_screen '\A> *\n*\z'
}

start_herdr() {
  run_line 'herdr --session "$SESSION_NAME"'
  wait_screen '(?m)(^|│)(>|-bash-[\d.]+\$) *$' 60
  sleep 2
}

prefix() {
  keys ctrl+b
  wait_screen PREFIX
}

. "$tape"
settle
screen | sed 's/[[:space:]]*$//' | awk 'NF{p=1; for(i=1;i<=b;i++) print ""; b=0; print; next} p{b++}' >"$frame"
