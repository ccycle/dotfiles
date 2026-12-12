#!/usr/bin/env bash
set -uo pipefail

src="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
failures=0

check() {
  if eval "$2"; then
    echo "ok   $1"
  else
    echo "FAIL $1"
    failures=$((failures + 1))
  fi
}

repo="$(mktemp -d)"
trap 'rm -rf "$repo"' EXIT
file=modules/demo/secrets.yaml
exports="$(printf 'removed: DUMMY-GONE-7f3a\nother: DUMMY-OTHER-c41e\nnested:\n  inner: DUMMY-NESTED-02bd\n  sibling: DUMMY-SIBLING-9a10\n' |
  "$src/.agents/skills/credentials-manager/scripts/make-fixture-repo.sh" "$repo" "$file")" || exit 1
eval "$exports"
key="$FIXTURE_AGE_KEY_FILE"
(cd "$repo" && nix fmt "$file" >/dev/null 2>&1 && git commit -qam formatted --amend)
remove="$repo/.agents/skills/credentials-manager/scripts/secret-remove.sh"
decrypt() { SOPS_AGE_KEY_FILE="$key" sops -d --extract "$1" "$repo/$file"; }
leaks() { grep -qE 'DUMMY-(GONE|OTHER|NESTED|SIBLING)' <<<"$1"; }
commits() { git -C "$repo" rev-list --count HEAD; }

out="$("$remove" "$file" 2>&1)"
rc=$?
check "missing --key is refused" '[ "$rc" -ne 0 ] && [ "$(commits)" = 1 ]'

echo '# dirty' >>"$repo/flake.nix"
out="$("$remove" --key removed "$file" 2>&1)"
rc=$?
check "dirty tree is refused" '[ "$rc" -ne 0 ] && [ "$(commits)" = 1 ] && [ "$(decrypt "[\"removed\"]")" = DUMMY-GONE-7f3a ]'
git -C "$repo" checkout -q -- flake.nix

out="$("$remove" --key absent "$file" 2>&1)"
rc=$?
check "absent key fails without committing" '[ "$rc" -ne 0 ] && [ "$(commits)" = 1 ]'
git -C "$repo" checkout -q -- "$file"

out="$("$remove" --key removed "$file" 2>&1)"
rc=$?
check "removal succeeds" '[ "$rc" -eq 0 ]'
check "target key is gone" '! decrypt "[\"removed\"]" >/dev/null 2>&1'
check "other keys untouched" '[ "$(decrypt "[\"other\"]")" = DUMMY-OTHER-c41e ] && [ "$(decrypt "[\"nested\"][\"inner\"]")" = DUMMY-NESTED-02bd ]'
check "output shows no secret value" '! leaks "$out"'
check "committed file passes the repo formatter" '(cd "$repo" && nix fmt -- --fail-on-change "$file" >/dev/null 2>&1)'
check "committed with default message, only the target file" '[ "$(git -C "$repo" log -1 --format=%s)" = "remove(secrets): $file key=removed" ] && [ "$(git -C "$repo" show --name-only --format= HEAD)" = "$file" ]'

out="$("$remove" --key nested.inner "$file" 2>&1)"
rc=$?
check "dotted key path removes the nested key only" '[ "$rc" -eq 0 ] && ! decrypt "[\"nested\"][\"inner\"]" >/dev/null 2>&1 && [ "$(decrypt "[\"nested\"][\"sibling\"]")" = DUMMY-SIBLING-9a10 ] && ! leaks "$out"'

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
