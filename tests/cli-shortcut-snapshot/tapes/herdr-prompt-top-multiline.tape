start 105 30
run_line 'eval "$(tests/cli-shortcut-snapshot/scripts/fake-top.sh)" && clear && echo READY-"1"'
wait_screen READY-1
start_herdr

open_popup() {
  prefix
  type_text t
  wait_screen 'Esc/Ctrl-C cancels'
  settle
}

open_popup
type_text 'fix the flaky test'
keys alt+enter
type_text 'keep the retry policy'
keys ctrl+j
type_text 'add a regression test'
wait_screen 'add a regression test'
keys enter
settle
prefix
type_text q
settle
run_line 'while [ ! -s "$SENT" ]; do sleep 0.1; done; clear; cat "$SENT"'
wait_screen '(?m)^sent to top:'
