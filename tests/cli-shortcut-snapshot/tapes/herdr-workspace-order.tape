start 105 30
start_herdr
prefix
type_text b
wait_screen spaces
run_line modules/herdr/tests/workspace-order/scripts/fixture.sh
wait_screen infra 30
wait_screen '(?m)^ +main +│' 30
settle
prefix
keys ctrl+p
wait_screen 📌
settle
run_line '/tmp/workspace-order-$SESSION_NAME/focus infra'
sleep 1
settle
prefix
keys shift+up
sleep 1
settle
prefix
keys shift+up
sleep 1
settle
prefix
keys shift+up
sleep 1
settle
run_line '/tmp/workspace-order-$SESSION_NAME/show'
wait_screen 'ORDER:'
