#!/usr/bin/env bash
set -euo pipefail
old="$1" new="$2" library="$3" user="$4" user_agents="$5"
uid="$(id -u -- "$user")"

as_root() { "$@"; }
as_user() { launchctl asuser "$uid" sudo --user="$user" -- "$@"; }

retire() {
  local tree="$1" installed="$2" run="$3" plist name
  for plist in "$old/$tree"/*.plist; do
    [ -e "$plist" ] || continue
    name="${plist##*/}"
    [ ! -e "$new/$tree/$name" ] || continue
    echo "removing service ${name%.plist}" >&2
    "$run" launchctl unload "$installed/$name" || true
    "$run" rm -f "$installed/$name"
  done
}

retire Library/LaunchAgents "$library/LaunchAgents" as_root
retire Library/LaunchDaemons "$library/LaunchDaemons" as_root
retire user/Library/LaunchAgents "$user_agents" as_user
