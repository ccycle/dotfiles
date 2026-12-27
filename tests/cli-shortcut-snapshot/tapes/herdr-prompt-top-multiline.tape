Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700
Set TypingSpeed 10ms

Type 'eval "$(tests/cli-shortcut-snapshot/scripts/fake-top.sh)"'
Enter
Sleep 1s

Type 'herdr --session "$SESSION_NAME"'
Enter
Sleep 2s

Ctrl+B
Sleep 300ms
Type "t"
Sleep 2500ms
Type "fix the flaky test"
Alt+Enter
Type "keep the retry policy"
Ctrl+J
Type "add a regression test"
Sleep 2s
Enter
Sleep 2s

Ctrl+B
Sleep 300ms
Type "q"
Sleep 1500ms
Type 'clear; cat "$SENT"'
Enter
Sleep 1500ms
