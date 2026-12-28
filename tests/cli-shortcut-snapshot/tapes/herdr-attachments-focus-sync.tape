start 105 30
run_line 'eval "$(modules/herdr/attachments/tests/focus-sync/scripts/setup.sh)" && test -n "$FOCUS_DEMO_ROOT" && echo SETUP-"DONE"'
wait_screen SETUP-DONE 300
start_herdr
prefix
type_text b
wait_screen spaces
run_line modules/herdr/attachments/tests/focus-sync/scripts/trigger.sh
wait_screen FOCUS-SYNC-DEMO-DONE 60
