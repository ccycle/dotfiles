start 139 35
run_line "export PS1='$ ' repo=\$(mktemp -d)"
run_line 'eval "$(printf '\''removed: DEMO-OLD\nother: DEMO-KEEP\n'\'' | .agents/skills/credentials-manager/scripts/make-fixture-repo.sh "$repo" modules/demo/secrets.yaml)" && cd "$repo" && echo FIXTURE-READY'
wait_screen 'FIXTURE-READY\n' 60
run_line clear
wait_screen '\A\$\s*\z'
run_line '.agents/skills/credentials-manager/scripts/secret-rotate.sh --key other --from-prompt --no-rebuild modules/demo/secrets.yaml'
wait_screen '\(hidden\):' 120
sleep 1
run_line a-new-secret-value
wait_screen '==> --no-rebuild given[\s\S]*\n\$\s*\z' 120
