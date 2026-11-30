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
cat >"$tmp/locked-signer" <<'SIGNER'
#!/usr/bin/env bash
echo "git-ssh-sign-rbw: rbw is locked; run 'rbw unlock' and retry" >&2
exit 1
SIGNER
chmod +x "$tmp/locked-signer"
git config --global user.name t
git config --global user.email t@example.invalid
git config --global gpg.format ssh
git config --global user.signingkey "$tmp/key"

"$here/signing-ready.sh" 2>"$tmp/err"
check "unsigned repo passes" "$?" 0

git config --global commit.gpgsign true
"$here/signing-ready.sh" 2>"$tmp/err"
check "working signer passes" "$?" 0

git config --global gpg.ssh.program "$tmp/locked-signer"
"$here/signing-ready.sh" 2>"$tmp/err"
check "locked signer is blocked" "$?" 3
check "locked signer names rbw unlock" "$(grep -c "rbw unlock" "$tmp/err")" 2

[ "$failures" -eq 0 ]
