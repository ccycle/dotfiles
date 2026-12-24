Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Type "herdr --session $SESSION_NAME"
Enter
Wait+Screen@60s /\]>/
Sleep 2s

Ctrl+B
Wait+Screen /PREFIX/
Type "b"
Wait+Screen /spaces/

Type "modules/herdr/attachments/tests/pr-state-sidebar/scripts/fixture.sh"
Enter
Wait+Screen@300s /PR-STATE-DEMO-DONE/
Sleep 1s
