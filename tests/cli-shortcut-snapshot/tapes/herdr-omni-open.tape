Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Hide
Type `eval "$(tests/cli-shortcut-snapshot/scripts/isolated-home.sh herdr-omni)" && clear`
Enter
Sleep 500ms
Show

Type "herdr --session $SESSION_NAME"
Enter
Wait+Screen@60s /\]>/
Sleep 2s

Ctrl+B
Wait+Screen /PREFIX/
Type "/"
Wait+Screen /Search session content/
Sleep 3s
