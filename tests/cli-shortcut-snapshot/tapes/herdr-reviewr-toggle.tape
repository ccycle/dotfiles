# Records modules/herdr/config.toml's `prefix+ctrl+r` -> persiyanov.reviewr.toggle
# binding actually firing. Launches herdr itself as the foreground
# interactive client of a disposable named session (via $SESSION_NAME,
# exported by scripts/run.sh) - not the remote `pane send-keys`/
# `terminal attach` control path, which never reaches herdr's keybinding
# router. See ../design.md.
Require herdr

Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 700

Hide
Type `cd "$(mktemp -d)" && git init -q -b demo && printf 'hello\nreviewr\n' >greeting.txt && clear`
Enter
Wait+Screen /\A\s*[^\n]{1,20}\s*\z/
Show

Type "herdr --session $SESSION_NAME"
Enter
Wait+Screen@60s /\]>/
Sleep 2s

Ctrl+B
Wait+Screen /PREFIX/
Ctrl+R
Wait+Screen /1 changed +\+2/
Sleep 1s
