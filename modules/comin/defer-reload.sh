#!/usr/bin/env bash
set -euo pipefail
label="$1" new_plist="$2" installed_plist="$3" marker="$4"
launchctl_no_such_service=113
status=0
comin_job="$(launchctl print "system/$label" 2>&1)" || status=$?
[ "$status" -ne "$launchctl_no_such_service" ] || exit 0
if [ "$status" -ne 0 ]; then
  echo "launchctl print system/$label failed ($status): $comin_job" >&2
  exit "$status"
fi
comin_pid="$(awk '$1 == "pid" && $2 == "=" { print $3; exit }' <<<"$comin_job")"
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
