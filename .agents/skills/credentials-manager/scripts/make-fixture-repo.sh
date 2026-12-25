#!/usr/bin/env bash
set -euo pipefail

usage="usage: make-fixture-repo.sh <empty-dir> <secrets-path-in-repo>  (plaintext YAML on stdin; prints shell exports for the fixture)"
repo="${1:?$usage}"
file="${2:?$usage}"
src="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
scripts=.agents/skills/credentials-manager/scripts
bws_agent=modules/agents/skills/bws/scripts/bws-agent
rbw_item=dummy-age-key

mkdir -p "$repo/bin" "$repo/modules/sops" "$repo/$(dirname "$file")" "$repo/$scripts" "$repo/$(dirname "$bws_agent")"
for f in secret-common.sh secret-remove.sh secret-rotate.sh sops-with-rbw check-recipients.sh; do
  cp "$src/$scripts/$f" "$repo/$scripts/"
done
cp "$src/$bws_agent" "$repo/$bws_agent"
cp "$src/flake.nix" "$src/flake.lock" "$repo/"

key="$repo/bin/dummy-age-key.txt"
age-keygen -o "$key" 2>/dev/null
pub="$(age-keygen -y "$key")"
real_rbw="$(command -v rbw || true)"
cat >"$repo/bin/rbw" <<EOF
#!/usr/bin/env bash
if [ "\$1 \$2" = "get $rbw_item" ]; then exec cat "$key"; fi
exec "${real_rbw:-false}" "\$@"
EOF
chmod +x "$repo/bin/rbw"
cat >"$repo/modules/sops/age-keys.nix" <<EOF
{ hosts.demo = "$pub"; transitionKeys = [ ]; rules = [ { path_regex = "$file\$"; hosts = [ "demo" ]; } ]; }
EOF
cat >"$repo/$file"
(cd "$repo" && SOPS_AGE_KEY_FILE="$key" sops -e -i --age "$pub" "$file")

git -C "$repo" init -q -b main
git -C "$repo" config user.name test
git -C "$repo" config user.email test@invalid
git -C "$repo" config commit.gpgsign false
git -C "$repo" add -A
git -C "$repo" commit -qm init

echo "export PATH='$repo/bin':\"\$PATH\" RBW_ITEM_NAME=$rbw_item FIXTURE_AGE_KEY_FILE='$key'"
