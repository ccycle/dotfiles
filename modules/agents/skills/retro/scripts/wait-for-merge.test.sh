#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
tmp="$(cd "$tmp" && pwd -P)"
trap 'rm -rf "$tmp"' EXIT
skills="$tmp/skills"
mkdir -p "$skills/retro/scripts" "$skills/forgejo-create-pr/scripts"
cp "$here/wait-for-merge.sh" "$here/fast-forward-base.sh" "$skills/retro/scripts/"
cp "$here/../../forgejo-create-pr/scripts/git-fetch-retry.sh" "$skills/forgejo-create-pr/scripts/"
cat >"$skills/forgejo-create-pr/scripts/signing-ready.sh" <<'EOF'
#!/usr/bin/env bash
exit "$(cat "$STUB_DIR/signing-rc")"
EOF
chmod +x "$skills/forgejo-create-pr/scripts/signing-ready.sh"
cp "$here/../../forgejo-create-pr/scripts/rebase-push.sh" "$skills/forgejo-create-pr/scripts/"
cat >"$skills/forgejo-create-pr/scripts/mergeable.sh" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$STUB_DIR/mergeable-calls"
exit "$(cat "$STUB_DIR/mergeable-rc")"
EOF
chmod +x "$skills/forgejo-create-pr/scripts/mergeable.sh"
failures=0
echo 0 >"$tmp/signing-rc"

check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

export GIT_CONFIG_GLOBAL="$tmp/gitconfig" GIT_CONFIG_NOSYSTEM=1 HOME="$tmp/home"
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
mkdir -p "$HOME" "$tmp/bin"
export PATH="$tmp/bin:$PATH" STUB_DIR="$tmp"

cat >"$tmp/bin/gh" <<'EOF'
#!/usr/bin/env bash
q=''
while [ $# -gt 0 ]; do
  [ "$1" = -q ] && q=$2
  shift
done
n=$(($(cat "$STUB_DIR/polls") + 1))
echo "$n" >"$STUB_DIR/polls"
state=$(sed -n "${n}p" "$STUB_DIR/states")
jq -nr --arg s "$state" --arg h "$(git --git-dir="$STUB_DIR/origin.git" rev-parse feature)" \
  '{state: ($s | ascii_upcase), baseRefName: "main", headRefOid: $h}' | jq -r "$q"
EOF
cat >"$tmp/bin/curl" <<'EOF'
#!/usr/bin/env bash
n=$(($(cat "$STUB_DIR/polls") + 1))
echo "$n" >"$STUB_DIR/polls"
state=$(sed -n "${n}p" "$STUB_DIR/states")
jq -n --arg s "$state" --arg h "$(git --git-dir="$STUB_DIR/origin.git" rev-parse feature)" \
  '{state: $s, merged: false, base: {ref: "main"}, head: {sha: $h}}'
EOF
chmod +x "$tmp/bin/gh" "$tmp/bin/curl"

setup() {
  local url=$1
  rm -rf "$tmp/origin.git" "$tmp/feature" "$tmp/other"
  git config --global --unset-all "url.$tmp/origin.git.insteadOf" 2>/dev/null
  git config --global "url.$tmp/origin.git.insteadOf" "$url"
  git init -q --bare -b main "$tmp/origin.git"
  git init -q -b main "$tmp/feature"
  git -C "$tmp/feature" remote add origin "$url"
  git -C "$tmp/feature" commit -q --allow-empty -m init
  git -C "$tmp/feature" push -q origin main
  git -C "$tmp/feature" switch -q -c feature
  echo feature >"$tmp/feature/f"
  git -C "$tmp/feature" add f
  git -C "$tmp/feature" commit -q -m feature
  git -C "$tmp/feature" push -q -u origin feature
  echo 0 >"$tmp/polls"
  rm -f "$tmp/mergeable-calls"
}

advance_base() {
  git clone -q "$tmp/origin.git" "$tmp/other"
  echo "${1:-other}" >"$tmp/other/${1:-g}"
  git -C "$tmp/other" add -A
  git -C "$tmp/other" commit -q -m "base moved"
  git -C "$tmp/other" push -q origin main
}
conflicting_base() { advance_base f; }

run_wait() {
  (cd "$tmp/feature" && "$skills/retro/scripts/wait-for-merge.sh" 7 "${1-true}" --interval 0) >"$tmp/out" 2>&1
  echo $? >"$tmp/rc"
}
rc_is() { [ "$(cat "$tmp/rc")" = "$1" ]; }
polls_are() { [ "$(cat "$tmp/polls")" = "$1" ]; }
out_has() { grep -q "$1" "$tmp/out"; }
base_in_head() { git --git-dir="$tmp/origin.git" merge-base --is-ancestor main feature; }
mergeable_called_with() { [ "$(cat "$tmp/mergeable-calls" 2>/dev/null)" = "$1" ]; }

for url in https://github.com/o/r https://forgejo.example.invalid/o/r; do
  setup "$url"
  printf 'open\nopen\nclosed\n' >"$tmp/states"
  run_wait
  check "$url on top of base: keeps waiting until closed (exit 1)" rc_is 1
  check "$url on top of base: polled three times" polls_are 3

  setup "$url"
  printf 'open\n' >"$tmp/states"
  run_wait ''
  check "$url without a verify command: usage error (exit 2)" rc_is 2
  check "$url without a verify command: never polls" polls_are 0
done

url=https://github.com/o/r
setup "$url"
advance_base
printf 'open\nopen\nclosed\n' >"$tmp/states"
run_wait
check "github behind base: rebases, keeps waiting until closed (exit 1)" rc_is 1
check "github behind base: pushed head contains the new base" base_in_head
check "github behind base: polled three times" polls_are 3

setup "$url"
conflicting_base
printf 'open\n' >"$tmp/states"
run_wait
check "github behind base with a conflict: exits 4" rc_is 4
check "github behind base with a conflict: names the file" out_has "conflict in f"

setup "$url"
advance_base
printf 'open\n' >"$tmp/states"
run_wait false
check "github behind base, verify fails: exits 4" rc_is 4
check "github behind base, verify fails: head not pushed" eval '! base_in_head'

real_git=$(command -v git)
mkdir -p "$tmp/stub"
cat >"$tmp/stub/git" <<'STUB'
#!/usr/bin/env bash
if [ "$1" = fetch ] && [ ! -e "$STUB_DIR/fetch-failed" ]; then
  : >"$STUB_DIR/fetch-failed"
  echo "error: cannot lock ref 'refs/remotes/origin/main'" >&2
  exit 1
fi
exec "$REAL_GIT" "$@"
STUB
chmod +x "$tmp/stub/git"

setup "$url"
rm -f "$tmp/fetch-failed"
printf 'open\nopen\nclosed\n' >"$tmp/states"
PATH="$tmp/stub:$PATH" REAL_GIT="$real_git" run_wait
check "github fetch loses a ref-lock race once: keeps waiting until closed (exit 1)" rc_is 1
check "github fetch loses a ref-lock race once: polled three times" polls_are 3

url=https://forgejo.example.invalid/o/r
for rc_expect in "0 1" "1 4" "3 5" "2 2" "4 1"; do
  read -r rc expect <<<"$rc_expect"
  setup "$url"
  advance_base
  echo "$rc" >"$tmp/mergeable-rc"
  printf 'open\nclosed\n' >"$tmp/states"
  run_wait 'make check'
  check "forgejo behind base, mergeable.sh exits $rc: wait exits $expect" rc_is "$expect"
  check "forgejo behind base, mergeable.sh exits $rc: called with remote, PR, verify" mergeable_called_with "origin 7 make check"
done

setup "$url"
advance_base
echo 0 >"$tmp/mergeable-rc"
: >"$tmp/mergeable-calls"
echo 3 >"$tmp/signing-rc"
printf 'open\nclosed\n' >"$tmp/states"
run_wait 'make check'
check "forgejo behind base, signing blocked: wait exits 5" rc_is 5
check "forgejo behind base, signing blocked: mergeable.sh not run" eval '! [ -s "$tmp/mergeable-calls" ]'

setup "$url"
advance_base
echo 0 >"$tmp/signing-rc"
echo 4 >"$tmp/mergeable-rc"
printf 'open\nopen\nopen\nclosed\n' >"$tmp/states"
run_wait 'make check'
check "forgejo base moved again on every rebase: keeps waiting until closed (exit 1)" rc_is 1
check "forgejo base moved again on every rebase: rebased on each poll" eval '[ "$(wc -l <"$tmp/mergeable-calls")" -eq 3 ]'

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  cat "$tmp/out"
  exit 1
}
echo "all checks passed"
