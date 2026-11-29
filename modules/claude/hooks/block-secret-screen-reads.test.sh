#!/usr/bin/env bash
set -uo pipefail

hook="$(cd "$(dirname "$0")" && pwd)/block-secret-screen-reads.py"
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
expect 2 "cat rendered nix access tokens" "cat /etc/nix/nix-access-tokens.conf"
expect 2 "masked read of nix access tokens still reads it" "sed -E 's/=.*/<hidden>/' /etc/nix/nix-access-tokens.conf"
expect 2 "read a sops-nix secret" "sudo cat /run/secrets/github_push_mirror_token"
expect 2 "nix config show dumps access-tokens" "nix config show | grep access"
expect 2 "nix config show access-tokens" "nix config show access-tokens"
expect 2 "legacy nix show-config" "nix show-config"
expect 0 "nix config show one other setting" "nix config show substituters"
expect 0 "presence check of rendered secret" "test -s /etc/nix/nix-access-tokens.conf"
expect 0 "ls rendered secret" "ls -l /run/secrets/rendered/nix-access-tokens.conf"
expect 0 "single-key rotation" ".agents/skills/credentials-manager/scripts/secret-rotate.sh --key forgejo_api_token --from-prompt modules/forgejo/secrets.yaml"

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
