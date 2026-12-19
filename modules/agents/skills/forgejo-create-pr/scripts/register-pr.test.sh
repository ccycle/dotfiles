#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: expected [$3], got [$2]"
    failures=$((failures + 1))
  fi
}

mkdir "$tmp/bin" "$tmp/empty" "$tmp/wt"
git -C "$tmp/wt" init -q
wt="$(git -C "$tmp/wt" rev-parse --show-toplevel)"
mkdir "$tmp/wt/sub"
cat >"$tmp/bin/herdr-contents" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$CALLS"
STUB
chmod +x "$tmp/bin/herdr-contents"
export CALLS="$tmp/calls"

(cd "$tmp/wt/sub" && PATH="$tmp/bin:$PATH" "$here/register-pr.sh" forge.example ccycle/dotfiles 7 "Add thing" >/dev/null)
check "exit status" "$?" 0
check "add then sync the worktree, so the badge gets pr_state" "$(cat "$CALLS")" "add https://forge.example/ccycle/dotfiles/pulls/7 --kind pr --title Add thing --added-by forgejo-create-pr --cwd $wt
sync --force --cwd $wt"

out="$(PATH="$tmp/empty" /bin/bash "$here/register-pr.sh" forge.example ccycle/dotfiles 7 t 2>&1)"
check "missing herdr-contents exits 0" "$?" 0
check "missing herdr-contents message" "${out%%;*}" "register-pr.sh: herdr-contents not in PATH"

"$here/register-pr.sh" a b >/dev/null 2>&1
check "wrong arg count" "$?" 2

exit "$failures"
