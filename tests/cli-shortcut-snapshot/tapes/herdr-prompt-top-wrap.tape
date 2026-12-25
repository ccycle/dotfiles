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
Sleep 2s
Type "BEGINMARK refactor the sync job so that each repository is fetched in its own worker, keep the retry policy unchanged, log every failure with the repository name, and add a regression test ENDMARK"
Sleep 2s
