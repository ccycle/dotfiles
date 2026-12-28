start 105 30
run_line 'eval "$(tests/cli-shortcut-snapshot/scripts/fake-top.sh)" && clear && echo READY-"1"'
wait_screen READY-1
start_herdr

open_popup() {
  prefix
  type_text t
  wait_screen 'Esc/Ctrl-C cancels'
  settle
}

open_popup
type_text 'BEGINMARK refactor the sync job so that each repository is fetched in its own worker, keep the retry policy unchanged, log every failure with the repository name, and add a regression test ENDMARK'
wait_screen ENDMARK
