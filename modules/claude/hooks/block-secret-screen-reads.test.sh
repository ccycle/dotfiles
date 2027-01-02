#!/usr/bin/env bash
set -uo pipefail

hook="$("$(dirname "$0")/build-bins.sh")/block-secret-screen-reads"
failures=0

run_hook() {
  jq -n --arg c "$1" '{tool_name: "Bash", tool_input: {command: $c}}' | "$hook" >/dev/null 2>&1
}

expect() {
  local want="$1" name="$2" cmd="$3"
  run_hook "$cmd"
  local got=$?
  if [ "$got" = "$want" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $want, got $got"
    failures=$((failures + 1))
  fi
}

incident_typed='herdr pane send-text w1:p2 '\''rbw unlock && EDITOR=vi .agents/skills/credentials-manager/scripts/sops-with-rbw edit modules/forgejo/secrets.yaml'\'''
expect 2 "incident: pre-typing sops-with-rbw edit" "$incident_typed"
expect 2 "sops -d piped to sed" "sops -d modules/forgejo/secrets.yaml | sed -E 's/token.*/<hidden>/'"
expect 2 "sops decrypt subcommand" "sops decrypt --output-type json modules/forgejo/secrets.yaml"
expect 2 "bare sops opens an editor" "EDITOR=vi sops modules/forgejo/secrets.yaml"
expect 2 "sops inside bash -c" "bash -c 'sops -d modules/forgejo/secrets.yaml'"
expect 2 "second line decrypts" $'git status\nsops -d modules/forgejo/secrets.yaml'
expect 0 "sops set via stdin" "printf %s x | jq -Rs . | sops-with-rbw set --value-stdin modules/forgejo/secrets.yaml '[\"k\"]'"
expect 0 "sops updatekeys" "sops updatekeys -y modules/forgejo/secrets.yaml"
expect 0 "grep for the word sops" "git grep -n sops -- modules"
expect 0 "quoted grep pattern naming sops" "grep -nE '^(sops|  age|    age):' modules/git/gitlab/secrets.yaml"
expect 0 "multi-line commit message with a sops line" $'git commit -m \x27subject\n\nsops writes the metadata block\n\x27'
expect 0 "heredoc commit message with a sops line" $'git commit -F - <<\'EOF\'\nsubject\n\nsops decrypt is blocked by the hook\nEOF'
expect 0 "heredoc file body starting with sops -d" $'cat <<EOF > notes.md\nsops -d modules/forgejo/secrets.yaml\nEOF'
expect 2 "command after a heredoc still checked" $'cat <<EOF\nnote\nEOF\nsops -d modules/forgejo/secrets.yaml'
expect 2 "heredoc fed to bash is executed" $'bash <<EOF\nsops -d modules/forgejo/secrets.yaml\nEOF'
expect 2 "heredoc piped to sh is executed" $'cat <<EOF | sh\nsops -d modules/forgejo/secrets.yaml\nEOF'
expect 2 "here-string does not open a heredoc" $'cat <<<x\nsops -d modules/forgejo/secrets.yaml'
expect 0 "grep for the rendered secret path" 'grep -c "/run/secrets" docs.md'
expect 0 "single-key rotation" ".agents/skills/credentials-manager/scripts/secret-rotate.sh --key forgejo_api_token --from-prompt modules/forgejo/secrets.yaml"
expect 2 "incident: bare bws secret list" "bws secret list 1eb2b445-0000-0000-0000-000000000000"
expect 2 "bws secret get inside bash -c" "bash -c 'bws secret get abc'"
expect 0 "bws project list" "bws project list"
expect 0 "bws-agent keys" "~/.claude/skills/bws/scripts/bws-agent keys 1eb2b445-0000-0000-0000-000000000000"
expect 0 "grep for bws secret" "git grep -n 'bws secret' -- modules"
expect 0 "rotation from bws" ".agents/skills/credentials-manager/scripts/secret-rotate.sh --key k --from-bws p b modules/forgejo/secrets.yaml"
expect 2 "sops -d -v bypass blocked" "sops -d -v modules/attic/secrets.yaml"
expect 2 "sops -dv combined short flag blocked" "sops -dv modules/attic/secrets.yaml"
expect 2 "sops --decrypt --version blocked" "sops --decrypt --version modules/attic/secrets.yaml"
expect 2 "sops -d -e conflicting flags blocked" "sops -d -e modules/attic/secrets.yaml"
expect 2 "sops -v with file blocked" "sops -v modules/attic/secrets.yaml"
expect 0 "sops --version alone allowed" "sops --version"
expect 0 "sops -v alone allowed" "sops -v"
expect 0 "sops help set allowed" "sops help set"
expect 0 "sops -e encrypt allowed" "sops -e -i modules/attic/secrets.yaml"
expect 2 "cat /run/secrets/foo blocked" "cat /run/secrets/foo"
expect 2 "head /etc/nix/nix-access-tokens.conf blocked" "head /etc/nix/nix-access-tokens.conf"
expect 2 "redirect from /run/secrets/foo blocked" "cat </run/secrets/foo"
expect 2 "bash -c reading /run/secrets/foo blocked" "bash -c 'cat /run/secrets/foo'"
expect 2 "private /etc/nix/nix-access-tokens.conf blocked" "cat /private/etc/nix/nix-access-tokens.conf"
expect 0 "test -e on a secret path allowed" "test -e /run/secrets/foo"
expect 0 "[ -s ] on a secret path allowed" "[ -s /run/secrets/foo ]"
expect 0 "existence tests chained with echo allowed" "test -f /run/secrets/foo && echo present || echo MISSING"
expect 2 "test comparing secret contents blocked" 'test "$(cat /run/secrets/foo)" = x'
expect 2 "existence test then cat blocked" "[ -e /run/secrets/foo ] && cat /run/secrets/foo"
expect 2 "quoted substitution in test operand blocked" 'test -e "$(cat /run/secrets/foo >/tmp/x)"'
expect 2 "assignment prefix reading a secret blocked" 'x="$(cat /run/secrets/foo)" test -e /run/secrets/foo'
expect 2 "test with a redirect blocked" "test -e /run/secrets/foo </run/secrets/foo"
expect 2 "ls of the secrets directory blocked" "ls /run/secrets/"
expect 2 "resolved secrets directory blocked" "cat /private/var/run/secrets.d/1/agent-forgejo-token"
reason="$(jq -n --arg c "bws secret list p" '{tool_name: "Bash", tool_input: {command: $c}}' | "$hook" 2>&1 >/dev/null)"
case "$reason" in
*bws-agent*) echo "ok   refusal message names bws-agent" ;;
*)
  echo "FAIL refusal message names bws-agent: $reason"
  failures=$((failures + 1))
  ;;
esac

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
