start 105 30
run_line "export PS1='$ ' repo=\$(mktemp -d)"
run_line 'eval "$(printf '\''removed: DEMO-OLD\nother: DEMO-KEEP\n'\'' | .agents/skills/credentials-manager/scripts/make-fixture-repo.sh "$repo" modules/demo/secrets.yaml)" && cd "$repo" && echo FIXTURE-READY'
wait_screen 'FIXTURE-READY\n' 60
run_line clear
wait_screen '\A\$\s*\z'
run_line "yq 'keys' modules/demo/secrets.yaml"
wait_screen '\- sops\n\$'
run_line '.agents/skills/credentials-manager/scripts/secret-remove.sh --key removed modules/demo/secrets.yaml'
wait_screen '==> Committed:[^\n]*\n\$' 120
run_line "yq 'keys' modules/demo/secrets.yaml"
wait_screen '\- other\n\- sops\n\$\s*\z'
