#!/usr/bin/env bash
set -euo pipefail
script="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/remove-retired.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$tmp/bin"
cat >"$tmp/bin/launchctl" <<'STUB'
#!/usr/bin/env bash
if [ "$1" = asuser ]; then
  shift 2
  exec "$@"
fi
echo "${AS_USER:-root} $*" >>"$LOG"
STUB
cat >"$tmp/bin/sudo" <<'STUB'
#!/usr/bin/env bash
export AS_USER="${1#--user=}"
shift 2
exec "$@"
STUB
chmod +x "$tmp/bin/launchctl" "$tmp/bin/sudo"

run() {
  LOG="$tmp/log" PATH="$tmp/bin:$PATH" bash "$script" \
    "$tmp/old" "$tmp/new" "$tmp/Library" "$(id -un)" "$tmp/agents" 2>/dev/null
}

mkdir -p "$tmp"/{old,new}/{Library/LaunchAgents,Library/LaunchDaemons,user/Library/LaunchAgents}
mkdir -p "$tmp"/Library/{LaunchAgents,LaunchDaemons} "$tmp/agents"
add() { touch "$tmp/old/$1/$3.plist" "$2/$3.plist"; }
add Library/LaunchAgents "$tmp/Library/LaunchAgents" gone-agent
add Library/LaunchDaemons "$tmp/Library/LaunchDaemons" gone-daemon
add user/Library/LaunchAgents "$tmp/agents" gone-user
add Library/LaunchDaemons "$tmp/Library/LaunchDaemons" kept
touch "$tmp/new/Library/LaunchDaemons/kept.plist" "$tmp/agents/foreign.plist"

run

expected="root unload $tmp/Library/LaunchAgents/gone-agent.plist
root unload $tmp/Library/LaunchDaemons/gone-daemon.plist
$(id -un) unload $tmp/agents/gone-user.plist"
diff <(echo "$expected") "$tmp/log"
left="$(cd "$tmp" && find Library agents -name '*.plist' | sort)"
diff <(printf '%s\n' Library/LaunchDaemons/kept.plist agents/foreign.plist | sort) <(echo "$left")

rm -rf "$tmp/old" "$tmp/log"
run
[ ! -e "$tmp/log" ]
echo ok
