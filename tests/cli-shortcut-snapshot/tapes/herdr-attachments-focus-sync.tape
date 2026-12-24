Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Type 'eval "$(modules/herdr/attachments/tests/focus-sync/scripts/setup.sh)" && test -n "$FOCUS_DEMO_ROOT" && echo SETUP-"DONE"'
Enter
Wait+Screen@300s /SETUP-DONE/

Type 'herdr --session "$SESSION_NAME"'
Enter
Wait+Screen@60s /\]>/
Sleep 2s

Ctrl+B
Wait+Screen /PREFIX/
Type "b"
Wait+Screen /spaces/

Type "modules/herdr/attachments/tests/focus-sync/scripts/trigger.sh"
Enter
Wait+Screen@60s /FOCUS-SYNC-DEMO-DONE/
Sleep 2s
