start 105 30
run_line "cd \"\$(mktemp -d)\" && git init -q -b demo && printf 'hello\\nreviewr\\n' >greeting.txt && clear && echo READY-'1'"
wait_screen READY-1
start_herdr
prefix
keys ctrl+r
wait_screen '1 changed +\+2'
