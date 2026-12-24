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
Type " "
Wait+Screen /commands/
Type "reviewr"
Wait+Screen /prefix\+ctrl\+r/
Sleep 1s
