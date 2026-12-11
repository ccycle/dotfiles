#!/usr/bin/env bash
set -euo pipefail
label="$1" plist="$2" marker="$3"
[ -e "$marker" ] || exit 0
rm -f "$marker"
launchctl bootout "system/$label" || true
for _ in 1 2 3 4 5 6 7 8 9 10; do
  launchctl bootstrap system "$plist" && exit 0
  sleep 1
done
echo "could not bootstrap $label from $plist" >&2
exit 1
