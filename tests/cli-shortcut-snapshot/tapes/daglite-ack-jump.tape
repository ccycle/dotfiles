start 120 30
run_line 'eval "$(modules/herdr/daglite/tests/view/setup.sh)" && echo SETUP-"DONE"'
wait_screen SETUP-DONE 300
start_herdr
run_line 'herdr plugin link "$GRAPH_DEMO_ROOT/plugin" >/dev/null && herdr worktree create --cwd "$GRAPH_DEMO_REPO" --branch demo-blocked --path "$GRAPH_DEMO_ROOT/demo-blocked" --label demo-blocked --no-focus --trust-repository >/dev/null && clear'
settle
prefix
keys shift+i
wait_screen 'Fix the login redirect' 30
keys ctrl+u
type_text 'type:issue'
wait_screen 'Bump flake inputs' 15
keys ctrl+x
keys ctrl+u
type_text status:deferred
wait_screen '1/1' 15
wait_screen 'Fix the login redirect' 15
keys enter
settle
run_line 'clear; herdr workspace list | jq -r ".result.workspaces[] | select(.focused) | \"FOCUSED=\" + .label"'
wait_screen 'FOCUSED=' 15
