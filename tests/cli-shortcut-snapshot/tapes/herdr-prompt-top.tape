Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Type 'eval "$(tests/cli-shortcut-snapshot/scripts/fake-top.sh)"'
Enter
Sleep 1s

Type 'herdr --session "$SESSION_NAME"'
Enter
Sleep 2s

Ctrl+B
Sleep 300ms
Type "t"
Sleep 2s
Type "first idea, half written"
Sleep 1500ms
Ctrl+N
Sleep 1500ms
Type "second idea"
Sleep 1500ms
Escape
Sleep 1500ms

Ctrl+B
Sleep 300ms
Type "t"
Sleep 2500ms
Tab
Sleep 1500ms
Tab
Sleep 1500ms
Enter
Sleep 2500ms

Ctrl+B
Sleep 300ms
Type "t"
Sleep 2500ms
Type ", now finished"
Sleep 1500ms
Enter
Sleep 2s

Ctrl+B
Sleep 300ms
Type "q"
Sleep 1500ms
Type 'clear; cat "$SENT"'
Enter
Sleep 1500ms
