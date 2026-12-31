start 120 30
run_line 'eval "$(modules/herdr/daglite/tests/view/setup.sh)" && echo SETUP-"DONE"'
wait_screen SETUP-DONE 300
start_herdr
run_line 'herdr plugin link "$GRAPH_DEMO_ROOT/plugin" >/dev/null && clear'
settle
prefix
keys shift+i
wait_screen 'query> @human' 30
wait_screen 'Fix the login redirect' 30
wait_screen 'login e2e passes' 30
keys ctrl+u
type_text 'type:criterion'
wait_screen 'query> type:criterion' 15
wait_screen 'all profiles build' 15
