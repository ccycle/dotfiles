start 105 30
run_line 'eval "$(tests/cli-shortcut-snapshot/scripts/isolated-home.sh herdr-omni)" && clear && echo READY-"1"'
wait_screen READY-1
start_herdr
prefix
type_text /
wait_screen 'Search session content'
wait_screen '\(36\)[^\n]*\n *│ +│ *\n[^\n]*Workspace overview' 30
