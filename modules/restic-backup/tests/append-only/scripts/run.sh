#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(git -C "$SUITE_DIR" rev-parse --show-toplevel)"

if [ -z "${RESTIC_APPEND_ONLY_TEST_INNER:-}" ]; then
  RESTIC_APPEND_ONLY_TEST_INNER=1 exec nix shell --inputs-from "$REPO_ROOT" \
    nixpkgs#restic nixpkgs#restic-rest-server nixpkgs#apacheHttpd nixpkgs#curl nixpkgs#jq -c "${BASH_SOURCE[0]}"
fi

images="$SUITE_DIR/../../images.json"
for pair in "restic:$(restic version | cut -d' ' -f2)" "restServer:$(rest-server --version | cut -d' ' -f4)"; do
  key=${pair%%:*} version=${pair#*:}
  tag=$(jq -r ".$key" "$images")
  [ "${tag##*:}" = "$version" ] || {
    echo "FAIL $images $key is $tag, but this test exercises nixpkgs $version; bump one to match the other"
    exit 1
  }
done

work="$(mktemp -d)"
server_pid=""
cleanup() {
  [ -z "$server_pid" ] || kill "$server_pid" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

user=writer
password=test-password
port=$((20000 + RANDOM % 20000))
printf '%s' "$password" | htpasswd -niB "$user" >"$work/htpasswd"
rest-server --listen "127.0.0.1:$port" --path "$work/repos" --append-only --private-repos \
  --htpasswd-file "$work/htpasswd" >"$work/server.log" 2>&1 &
server_pid=$!
until curl -s -o /dev/null "http://127.0.0.1:$port/"; do sleep 0.2; done

export RESTIC_PASSWORD=repo-password
remote="rest:http://$user:$password@127.0.0.1:$port/$user/"
local_repo="$work/repos/$user"
mkdir "$work/src"
snapshot_count() { restic -r "$1" snapshots --json | jq length; }
expect() { [ "$2" = "$3" ] || {
  echo "FAIL $1: got '$2', want '$3'"
  exit 1
}; }

restic -r "$remote" init -q
for i in 1 2 3; do
  echo "$i" >"$work/src/file"
  restic -r "$remote" backup -q "$work/src"
done
expect "three snapshots over HTTP" "$(snapshot_count "$remote")" 3

if curl -sf -o /dev/null "http://127.0.0.1:$port/other/config"; then
  echo "FAIL unauthenticated request was served"
  exit 1
fi
if restic -r "$remote" forget --prune --keep-last 1 >/dev/null 2>&1; then
  echo "FAIL writer credential could forget and prune"
  exit 1
fi
expect "snapshots survive a remote forget attempt" "$(snapshot_count "$local_repo")" 3

restic -r "$local_repo" forget --prune --keep-last 1 -q
expect "local prune keeps one snapshot" "$(snapshot_count "$local_repo")" 1
restic -r "$local_repo" check -q
echo "append-only: ok"
