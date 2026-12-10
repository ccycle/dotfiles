Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Type "HERDR_CONFIG_PATH=$PWD/modules/herdr/config.toml herdr --session $SESSION_NAME"
Enter
Sleep 2s

Ctrl+B
Sleep 300ms
Type "/"
Sleep 2500ms
