#!/usr/bin/env bash
set -euo pipefail

dir="$(cd "$(dirname "$0")" && pwd)"
cd "$dir/../../.."
file=modules/agents/credentials/secrets.yaml
[ ! -e "$file" ] || {
  echo "provision.sh: $file exists; rotate single keys with .agents/skills/credentials-manager/scripts/secret-rotate.sh" >&2
  exit 1
}

umask 077
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

ask() {
  local value
  read -rsp "$1: " value
  echo >&2
  [ -n "$value" ] || {
    echo "provision.sh: empty value; nothing written" >&2
    exit 1
  }
  printf '%s' "$value" >"$tmp/$2"
}

ask "Forgejo token (scope: repository read and write)" forgejo
ask "GitHub PAT, write (fine-grained, contents and pull requests)" github-write
ask "GitHub PAT, read-only (fine-grained)" github-readonly
ask "Bitwarden Secrets Manager machine-account token" bws
ssh-keygen -q -t ed25519 -N '' -C agent@dotfiles -f "$tmp/key"

jq -n \
  --rawfile forgejo "$tmp/forgejo" \
  --rawfile write "$tmp/github-write" \
  --rawfile readonly "$tmp/github-readonly" \
  --rawfile bws "$tmp/bws" \
  --rawfile key "$tmp/key" \
  '{"agent-forgejo-token": $forgejo, "agent-github-write-pat": $write,
    "agent-github-readonly-pat": $readonly, "agent-bws-token": $bws, "agent-signing-key": $key}' |
  sops encrypt --filename-override "$file" --input-type json --output-type yaml /dev/stdin >"$tmp/secrets.yaml"
cp "$tmp/secrets.yaml" "$file"
cp "$tmp/key.pub" "$dir/id_ed25519_agent.pub"
chmod 644 "$file" "$dir/id_ed25519_agent.pub"
nix fmt "$file" >/dev/null

echo
echo "Register this public key as a signing key on Forgejo (Settings > SSH keys, then Verify) and GitHub (New SSH key, type Signing):"
cat "$dir/id_ed25519_agent.pub"
read -rp "Forgejo verification token (from the Verify dialog): " token
printf '%s' "$token" | ssh-keygen -Y sign -n gitea -f "$tmp/key"
read -rp "Paste the signature above into Forgejo, then press Enter "
