start 120 30
run_line 'eval "$(modules/herdr/daglite/tests/view/setup.sh)" && modules/herdr/daglite/target/debug/daglite issue close "$GRAPH_DEMO_BLOCKED" >/dev/null && echo SETUP-"DONE"'
wait_screen SETUP-DONE 300
start_herdr
run_line 'herdr plugin link "$GRAPH_DEMO_ROOT/plugin" >/dev/null && clear'
settle
prefix
keys ctrl+g
wait_screen 'Tree:1/1' 30
wait_screen '\[Enter\]Graph' 30
