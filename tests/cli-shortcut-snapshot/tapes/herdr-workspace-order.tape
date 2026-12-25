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

Type "modules/herdr/tests/workspace-order/scripts/fixture.sh"
Enter
Sleep 4s

Ctrl+B
Sleep 300ms
Ctrl+P
Sleep 2s

Type "/tmp/workspace-order-$SESSION_NAME/focus infra"
Enter
Sleep 1s
Ctrl+B
Sleep 300ms
Set TypingSpeed 0
Escape
Type "[1;2A"
Set TypingSpeed 50ms
Sleep 1500ms
Ctrl+B
Sleep 300ms
Set TypingSpeed 0
Escape
Type "[1;2A"
Set TypingSpeed 50ms
Sleep 1500ms
Ctrl+B
Sleep 300ms
Set TypingSpeed 0
Escape
Type "[1;2A"
Set TypingSpeed 50ms
Sleep 1500ms

Type "/tmp/workspace-order-$SESSION_NAME/show"
Enter
Sleep 2s
