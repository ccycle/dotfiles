#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

export HOME="$tmp/home"
dir="$HOME/Library/Application Support/rbw"
config="$dir/config.json"
calls="$tmp/rbw-calls"
cat >"$tmp/rbw" <<STUB
#!/usr/bin/env bash
echo "\$*" >>"$calls"
mkdir -p "$dir"
echo '{"email":null,"lock_timeout":3600,"pinentry":"pinentry"}' >"$config"
STUB
chmod +x "$tmp/rbw"
run() { bash "$here/set-rbw-config.sh" "$tmp/rbw" "$(command -v jq)" "$@" >/dev/null; }
values() { jq -c '[.email, .pinentry, .lock_timeout]' "$config"; }

missing_file_is_created_by_rbw() {
  run /a 28800 && [ "$(values)" = '[null,"/a",28800]' ] && [ -s "$calls" ]
}
check "missing config is created through rbw" missing_file_is_created_by_rbw

existing_file_is_edited_without_rbw() {
  : >"$calls"
  echo '{"email":"e","lock_timeout":28800,"pinentry":"/a"}' >"$config"
  run /b 60 && [ "$(values)" = '["e","/b",60]' ] && [ ! -s "$calls" ] &&
    [ "$(ls "$dir")" = config.json ]
}
check "existing config is edited without stopping the agent" existing_file_is_edited_without_rbw

broken_file_fails_and_is_kept() {
  echo 'not json' >"$config"
  ! run /c 60 2>/dev/null && [ "$(cat "$config")" = 'not json' ]
}
check "unparsable config fails and is left alone" broken_file_fails_and_is_kept

exit "$((failures > 0))"
