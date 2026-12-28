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
type_text 'first idea, half written'
wait_screen 'half written'
keys esc
settle
open_popup
type_text 'second idea'
wait_screen 'second idea'
keys enter
settle
prefix
type_text q
settle
run_line 'while [ ! -s "$SENT" ]; do sleep 0.1; done; clear; cat "$SENT"'
wait_screen '(?m)^sent to top:'
