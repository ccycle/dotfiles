Require sops
Require age-keygen
Require yq

Set Shell "bash"
Set FontSize 14
Set Width 1400
Set Height 700
Set TypingSpeed 30ms

Hide
Type `export PS1='$ ' repo=$(mktemp -d)`
Enter
Type `eval "$(printf 'removed: DEMO-OLD\nother: DEMO-KEEP\n' | .agents/skills/credentials-manager/scripts/make-fixture-repo.sh "$repo" modules/demo/secrets.yaml)" && cd "$repo" && echo FIXTURE-READY`
Enter
Wait+Screen@60s /FIXTURE-READY\n/
Type "clear"
Enter
Wait+Screen /\A\$\s*\z/
Show

Type ".agents/skills/credentials-manager/scripts/secret-rotate.sh --key other --from-prompt --no-rebuild modules/demo/secrets.yaml"
Enter
Wait+Screen@120s /\(hidden\):/
Sleep 1s
Type "a-new-secret-value"
Sleep 1s
Enter
Wait+Screen@120s /==> --no-rebuild given/
Sleep 3s
