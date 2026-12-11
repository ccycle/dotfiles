#!/usr/bin/env bash
set -euo pipefail
new_plist="$1" installed_plist="$2" marker="$3"
[ "${COMIN_RELOADS_ITSELF_AFTER_DEPLOY:-}" = 1 ] || exit 0
[ -e "$installed_plist" ] || exit 0
if diff -q "$new_plist" "$installed_plist" >/dev/null; then exit 0; fi
rm -f "$installed_plist"
cp "$new_plist" "$installed_plist"
touch "$marker"
echo "deferring reload of $(basename "$installed_plist" .plist) until comin's post-deployment command" >&2
