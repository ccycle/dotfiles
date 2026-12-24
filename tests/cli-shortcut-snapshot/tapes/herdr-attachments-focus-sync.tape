Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Type 'eval "$(modules/herdr/attachments/tests/focus-sync/scripts/setup.sh)"'
Enter
Sleep 2s

Type 'herdr --session "$SESSION_NAME"'
Enter
Sleep 2s

Ctrl+B
Sleep 300ms
Type "b"
Sleep 1s

Type "modules/herdr/attachments/tests/focus-sync/scripts/trigger.sh"
Enter
Wait+Screen@60s /FOCUS-SYNC-DEMO-DONE/
Sleep 2s
