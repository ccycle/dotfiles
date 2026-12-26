#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_CONFIG_GLOBAL="$tmp/gitconfig" GIT_CONFIG_NOSYSTEM=1
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: expected [$3], got [$2]"
    failures=$((failures + 1))
  fi
}

git init -q "$tmp/repo"
cd "$tmp/repo" || exit 1
ssh-keygen -q -t ed25519 -N '' -f "$tmp/key"
cat >"$tmp/broken-signer" <<'SIGNER'
#!/usr/bin/env bash
echo "cannot load signing key" >&2
exit 1
SIGNER
chmod +x "$tmp/broken-signer"
git config --global user.name t
git config --global user.email t@example.invalid
git config --global gpg.format ssh
git config --global user.signingkey "$tmp/key"

"$here/signing-ready.sh" 2>"$tmp/err"
check "unsigned repo passes" "$?" 0

git config --global commit.gpgsign true
"$here/signing-ready.sh" 2>"$tmp/err"
check "working signer passes" "$?" 0

git config --global gpg.ssh.program "$tmp/broken-signer"
"$here/signing-ready.sh" 2>"$tmp/err"
check "broken signer is blocked" "$?" 3
check "broken signer points at the key file" "$(grep -c "sops-nix" "$tmp/err")" 1

[ "$failures" -eq 0 ]
