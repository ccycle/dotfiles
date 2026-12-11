#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-signed.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

ssh-keygen -q -t ed25519 -N '' -f "$work/key"
printf 'test@example.invalid %s\n' "$(cat "$work/key.pub")" >"$work/allowed_signers"

git init -q --bare "$work/origin.git"
git init -q "$work/repo"
cd "$work/repo" || exit 1
git config user.name test
git config user.email test@example.invalid
git config gpg.format ssh
git config user.signingkey "$work/key"
git config gpg.ssh.program ssh-keygen
git config gpg.ssh.allowedSignersFile "$work/allowed_signers"
git config commit.gpgsign true
git remote add origin "$work/origin.git"
git commit -q --allow-empty -m base
git push -q origin HEAD:main

check() {
  local name="$1" expected="$2"
  "$script" origin >"$work/out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected, got $actual"
    cat "$work/out"
    failures=$((failures + 1))
  fi
}

git commit -q --allow-empty -m signed
check "signed commit passes" 0

git reset -q --hard "$(git commit-tree -p HEAD -m unsigned 'HEAD^{tree}')"
check "commit-tree commit fails" 1

git config commit.gpgsign false
check "skipped when signing is off" 0

exit "$failures"
