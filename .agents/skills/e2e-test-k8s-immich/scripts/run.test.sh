#!/usr/bin/env bash
set -euo pipefail

script="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/run.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/bin" "$tmp/lab"
for cmd in orb kubectl curl; do
  printf '#!/bin/sh\necho "%s $*" >>"%s/calls"\nexit 1\n' "$cmd" "$tmp" >"$tmp/bin/$cmd"
  chmod +x "$tmp/bin/$cmd"
done

run() {
  : >"$tmp/calls"
  status=0
  out="$(PATH="$tmp/bin:/usr/bin:/bin" K8S_LAB_DIR="$tmp/lab" bash "$script" "$@" 2>&1)" || status=$?
}

die() {
  echo "FAIL: $1 (status=$status, output: $out, calls: $(cat "$tmp/calls"))" >&2
  exit 1
}

for args in "" "--yes" "--accept-production-outage --yes"; do
  read -ra argv <<<"$args"
  run ${argv[@]+"${argv[@]}"}
  [ "$status" -ne 0 ] || die "'$args' was accepted"
  [ ! -s "$tmp/calls" ] || die "'$args' ran a command before refusing"
  grep -q -- "run.sh --accept-production-outage" <<<"$out" || die "'$args' error does not name the fix"
done

run --accept-production-outage
grep -qx "orb start k8s" "$tmp/calls" || die "acknowledged run did not start the cluster"

echo "PASS"
