Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Type "herdr --session $SESSION_NAME"
Enter
Sleep 2s

Ctrl+B
Sleep 300ms
Type "b"
Sleep 1s

Type "modules/herdr/attachments/tests/pr-state-sidebar/scripts/fixture.sh"
Enter
Wait+Screen@60s /PR-STATE-DEMO-DONE/
Sleep 1s
