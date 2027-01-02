start 120 30
run_line 'eval "$(modules/herdr/daglite/tests/view/setup.sh)" && echo SETUP-"DONE"'
wait_screen SETUP-DONE 300
start_herdr
run_line 'herdr plugin link "$GRAPH_DEMO_ROOT/plugin" >/dev/null && clear'
settle
prefix
keys shift+i
wait_screen 'Fix the login redirect' 30
keys ctrl+r
wait_screen 'answer:' 15
type_text 'the prod one'
keys enter
wait_screen 'query> @human' 15
keys ctrl+u
type_text 'type:question'
wait_screen 'Q:DONE' 15
keys ctrl+u
type_text 'type:issue'
wait_screen 'Bump flake inputs' 15
keys ctrl+o
keys ctrl+u
type_text 'status:completed'
wait_screen 'DONE   p2 Fix the login redirect' 15
