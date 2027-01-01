start 120 30
run_line 'eval "$(modules/herdr/daglite/tests/view/setup.sh)" && echo SETUP-"DONE"'
wait_screen SETUP-DONE 300
start_herdr
run_line 'herdr plugin link "$GRAPH_DEMO_ROOT/plugin" >/dev/null && clear'
settle
prefix
keys ctrl+g
wait_screen 'Fix the login redirect' 30
wait_screen 'Bump flake inputs' 30
wait_screen '\[Enter\]Graph' 30
keys down
wait_screen 'Tree:2/2' 30
keys up
wait_screen 'Tree:1/2' 30
keys down
wait_screen 'Tree:2/2' 30
keys enter
wait_screen '\[Esc\]Trees' 30
keys esc
wait_screen '\[Enter\]Graph' 30
keys enter
wait_screen '\[Esc\]Trees' 30
