#!/usr/bin/env bash
set -euo pipefail
label="$1" new_plist="$2" installed_plist="$3" marker="$4"
comin_pid="$(launchctl print "system/$label" 2>/dev/null | awk '$1 == "pid" && $2 == "=" { print $3; exit }')"
[ -n "$comin_pid" ] || exit 0
pid=$$
while [ "$pid" -gt 1 ] && [ "$pid" != "$comin_pid" ]; do
  pid="$(ps -o ppid= -p "$pid" | tr -d ' ')"
done
[ "$pid" = "$comin_pid" ] || exit 0
[ -e "$installed_plist" ] || exit 0
if diff -q "$new_plist" "$installed_plist" >/dev/null; then exit 0; fi
rm -f "$installed_plist"
cp "$new_plist" "$installed_plist"
touch "$marker"
echo "deferring reload of $label until comin's post-deployment command" >&2
