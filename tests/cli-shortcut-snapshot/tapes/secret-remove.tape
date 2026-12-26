Require sops
Require age-keygen
Require yq

Set Shell "bash"
Set FontSize 16
Set Width 1200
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

Type "yq 'keys' modules/demo/secrets.yaml"
Enter
Sleep 1s
Type ".agents/skills/credentials-manager/scripts/secret-remove.sh --key removed modules/demo/secrets.yaml"
Enter
Wait+Screen@120s /==> Committed:/
Sleep 1s
Type "yq 'keys' modules/demo/secrets.yaml"
Enter
Sleep 3s
