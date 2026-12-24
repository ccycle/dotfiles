#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
tmp="$(cd "$tmp" && pwd -P)"
trap 'rm -rf "$tmp"' EXIT
skills="$tmp/skills"
mkdir -p "$skills/forgejo-create-pr/scripts"
cp "$here/../../forgejo-create-pr/scripts/api-url.sh" "$skills/forgejo-create-pr/scripts/"
cat >"$skills/forgejo-create-pr/scripts/rebase-push.sh" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$STUB_DIR/rebase-push-calls"
exit 99
EOF
cat >"$skills/forgejo-create-pr/scripts/mergeable.sh" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$STUB_DIR/mergeable-calls"
exit 99
EOF
chmod +x "$skills/forgejo-create-pr/scripts/rebase-push.sh" "$skills/forgejo-create-pr/scripts/mergeable.sh"
failures=0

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
if [ "$state" = "open, skill removed" ]; then
  rm -rf "$STUB_DIR/skills/reflect"
  state=open
fi
if [ "$state" = "error" ]; then
  exit 1
fi
jq -nr --arg s "$state" \
  '{state: ($s | ascii_upcase), baseRefName: "main"}' | jq -r "$q"
EOF
cat >"$tmp/bin/curl" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "${@: -1}" >>"$STUB_DIR/curl-urls"
n=$(($(cat "$STUB_DIR/polls") + 1))
echo "$n" >"$STUB_DIR/polls"
state=$(sed -n "${n}p" "$STUB_DIR/states")
if [ "$state" = "open, skill removed" ]; then
  rm -rf "$STUB_DIR/skills/reflect"
  state=open
fi
if [ "$state" = "error" ]; then
  exit 22
fi
merged=false
api_state=$state
if [ "$state" = "merged" ]; then
  merged=true
  api_state=closed
fi
jq -n --arg s "$api_state" --argjson m "$merged" \
  '{state: $s, merged: $m, base: {ref: "main"}}'
EOF
cat >"$tmp/bin/herdr-attachments" <<'EOF'
#!/usr/bin/env bash
printf '%s %s\n' "$PWD" "$*" >>"$STUB_DIR/contents-calls"
EOF
chmod +x "$tmp/bin/gh" "$tmp/bin/curl" "$tmp/bin/herdr-attachments"

setup() {
  local url=$1
  rm -rf "$tmp/origin.git" "$tmp/feature" "$tmp/other" "$tmp/main-checkout"
  mkdir -p "$skills/reflect/scripts"
  cp "$here/wait-for-merge.sh" "$skills/reflect/scripts/"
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
  rm -f "$tmp/mergeable-calls" "$tmp/rebase-push-calls" "$tmp/curl-urls" "$tmp/contents-calls"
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
  (cd "$tmp/feature" && "$skills/reflect/scripts/wait-for-merge.sh" "${REMOTE:-origin}" 7 --interval 0 "$@") >"$tmp/out" 2>&1
  echo $? >"$tmp/rc"
}
contents_synced_once() { [ "$(cat "$tmp/contents-calls" 2>/dev/null)" = "$tmp/feature sync --force --cwd $tmp/feature" ]; }
rc_is() { [ "$(cat "$tmp/rc")" = "$1" ]; }
polls_are() { [ "$(cat "$tmp/polls")" = "$1" ]; }
base_in_head() { git --git-dir="$tmp/origin.git" merge-base --is-ancestor main feature; }
no_rebase_scripts_called() { [ ! -s "$tmp/mergeable-calls" ] && [ ! -s "$tmp/rebase-push-calls" ]; }
base_checkout_current() { [ "$(git -C "$tmp/main-checkout" rev-parse HEAD)" = "$(git --git-dir="$tmp/origin.git" rev-parse main)" ]; }

for url in https://github.com/o/r https://forgejo.example.invalid/o/r; do
  setup "$url"
  printf 'open\nopen\nclosed\n' >"$tmp/states"
  run_wait
  check "$url on top of base: keeps waiting until closed (exit 1)" rc_is 1
  check "$url on top of base: polled three times" polls_are 3
  check "$url closed: syncs herdr-attachments once for the worktree" contents_synced_once

  setup "$url"
  printf 'open\nmerged\n' >"$tmp/states"
  run_wait
  check "$url merged: exits 0" rc_is 0
  check "$url merged: polled twice" polls_are 2
  check "$url merged: syncs herdr-attachments once for the worktree" contents_synced_once
  check "$url merged: reports the base branch with no sibling scripts present" grep -qx "PR #7 is merged into main." "$tmp/out"

  setup "$url"
  git -C "$tmp/feature" worktree add -q "$tmp/main-checkout" main
  advance_base
  printf "open, skill removed\nmerged\n" >"$tmp/states"
  run_wait
  check "$url skill directory removed mid-wait: exits 0" rc_is 0
  check "$url skill directory removed mid-wait: directory is gone" test ! -e "$skills/reflect"
  base=$(sed -n "s/^PR #7 is merged into \(.*\)\.\$/\1/p" "$tmp/out")
  (cd "$tmp/feature" && "$here/fast-forward-base.sh" origin "$base") >>"$tmp/out" 2>&1
  check "$url skill directory removed mid-wait: reported base fast-forwards the base checkout" base_checkout_current

  setup "$url"
  advance_base
  head_before=$(git --git-dir="$tmp/origin.git" rev-parse feature)
  printf 'open\nopen\nclosed\n' >"$tmp/states"
  run_wait
  head_after=$(git --git-dir="$tmp/origin.git" rev-parse feature)
  check "$url behind base: keeps waiting until closed (exit 1)" rc_is 1
  check "$url behind base: polled three times" polls_are 3
  check "$url behind base: does not rebase or force-push" eval '[ "$head_before" = "$head_after" ] && ! base_in_head'
  check "$url behind base: never calls mergeable.sh or rebase-push.sh" no_rebase_scripts_called

  setup "$url"
  conflicting_base
  printf 'open\nclosed\n' >"$tmp/states"
  run_wait
  check "$url behind conflicting base: keeps waiting until closed (exit 1)" rc_is 1
  check "$url behind conflicting base: never calls mergeable.sh or rebase-push.sh" no_rebase_scripts_called

  setup "$url"
  printf 'error\nmerged\n' >"$tmp/states"
  run_wait
  check "$url one failed status query: retries and exits 0 on merge" rc_is 0
  check "$url one failed status query: polled twice" polls_are 2

  setup "$url"
  printf 'error\nerror\nopen\nerror\nerror\nmerged\n' >"$tmp/states"
  run_wait
  check "$url failures separated by a success: count resets, exits 0" rc_is 0

  setup "$url"
  printf 'error\nerror\nerror\nerror\nerror\n' >"$tmp/states"
  run_wait
  check "$url every status query fails: exits 2" rc_is 2
  check "$url every status query fails: gives up after three polls" polls_are 3

  setup "$url"
  printf 'open\n' >"$tmp/states"
  run_wait 'make check'
  check "$url unexpected extra argument: usage error (exit 2)" rc_is 2
  check "$url unexpected extra argument: never polls" polls_are 0
done

setup https://forgejo.example.invalid/o/r
git -C "$tmp/feature" remote rename origin forgejo
git -C "$tmp/feature" remote add origin https://github.com/o/r
printf 'merged\n' >"$tmp/states"
REMOTE=forgejo run_wait
check "Forgejo PR in a clone whose origin is GitHub: exits 0" rc_is 0
check "Forgejo PR in a clone whose origin is GitHub: reports merged" grep -q "PR #7 is merged into main" "$tmp/out"
check "Forgejo PR in a clone whose origin is GitHub: queries the Forgejo API" grep -qx "https://forgejo.example.invalid/api/v1/repos/o/r/pulls/7" "$tmp/curl-urls"

setup https://github.com/o/r
printf 'open\n' >"$tmp/states"
(cd "$tmp/feature" && "$skills/reflect/scripts/wait-for-merge.sh" 7 --interval 0) >"$tmp/out" 2>&1
echo $? >"$tmp/rc"
check "missing remote argument: usage error (exit 2)" rc_is 2
check "missing remote argument: never polls" polls_are 0

REMOTE=nosuch run_wait
check "unknown remote: exits 2" rc_is 2
check "unknown remote: error lists the remotes to choose from" grep -q "origin" "$tmp/out"

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  cat "$tmp/out"
  exit 1
}
echo "all checks passed"
