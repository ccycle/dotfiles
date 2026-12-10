#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
image=$(jq -r .restic "$SUITE_DIR/../../images.json")

work="$(cd -P "$(mktemp -d)" && pwd)"
trap 'rm -rf "$work"' EXIT
src="$work/src"
mkdir -p "$src/space" "$work/repo" "$work/restore"
echo data >"$src/space/file"
xattr -w user.oc.id 7c9e6679-7425-40de-944b-e07fc1f90ae7 "$src/space"
xattr -w user.oc.name "space with ünïcode" "$src/space"
xattr -wx user.oc.tmtime 0001ff7f00 "$src/space/file"

restic() {
  docker run --rm -e RESTIC_PASSWORD=test -v "$work/repo:/repo" -v "$src:$src:ro" -v "$work/restore:/restore" \
    "$image" --repo /repo "$@"
}
restic init -q
restic backup -q "$src"
restic restore latest --target /restore -q

dump() { (cd "$1" && for p in space space/file; do for n in $(xattr "$p" | grep '^user\.' | sort); do
  printf '%s %s %s\n' "$p" "$n" "$(xattr -px "$n" "$p" | tr -d ' \n')"
done; done); }
want=$(dump "$src")
got=$(dump "$work/restore$src")
[ "$(printf '%s\n' "$want" | wc -l | tr -d ' ')" = 3 ] || {
  echo "FAIL fixture: expected 3 user.* xattrs, got: $want"
  exit 1
}
[ "$got" = "$want" ] || {
  printf 'FAIL user.* xattrs changed through %s\nwant:\n%s\ngot:\n%s\n' "$image" "$want" "$got"
  exit 1
}
echo "container-xattrs: ok"
