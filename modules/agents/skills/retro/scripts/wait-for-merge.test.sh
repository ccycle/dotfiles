#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
tmp="$(cd "$tmp" && pwd -P)"
trap 'rm -rf "$tmp"' EXIT
skills="$tmp/skills"
mkdir -p "$skills/retro" "$skills/forgejo-create-pr/scripts"
cp -R "$here" "$skills/retro/scripts"
cp "$here/../../forgejo-create-pr/scripts/rebase-push.sh" "$skills/forgejo-create-pr/scripts/"
cat >"$skills/forgejo-create-pr/scripts/mergeable.sh" <<'EOF'
#!/usr/bin/env bash
echo "$*" >"$STUB_DIR/mergeable-args"
"$(dirname "$0")/rebase-push.sh" . "$1" main "$3"
EOF
chmod +x "$skills/forgejo-create-pr/scripts/mergeable.sh"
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
jq -nr --arg s "$state" --arg h "$(git -C "$STUB_DIR/origin.git" rev-parse feature)" \
  '{state: ($s | ascii_upcase), baseRefName: "main", headRefOid: $h}' | jq -r "$q"
EOF
cat >"$tmp/bin/curl" <<'EOF'
#!/usr/bin/env bash
n=$(($(cat "$STUB_DIR/polls") + 1))
echo "$n" >"$STUB_DIR/polls"
state=$(sed -n "${n}p" "$STUB_DIR/states")
jq -n --arg s "$state" --arg h "$(git -C "$STUB_DIR/origin.git" rev-parse feature)" \
  '{state: (if $s == "merged" then "closed" else $s end), merged: ($s == "merged"), base: {ref: "main"}, head: {sha: $h}}'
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
  git -C "$tmp/feature" commit -q --allow-empty -m feature
  git -C "$tmp/feature" push -q origin feature
  git -C "$tmp/feature" branch -q -u origin/feature
  git -C "$tmp/feature" rev-parse HEAD >"$tmp/head"
  echo 0 >"$tmp/polls"
  rm -f "$tmp/verified" "$tmp/mergeable-args"
}

advance_base() {
  git clone -q "$tmp/origin.git" "$tmp/other"
  echo base >"$tmp/other/${1:-base.txt}"
  git -C "$tmp/other" add -A
  git -C "$tmp/other" commit -q -m "base moved"
  git -C "$tmp/other" push -q origin main
}

conflict_with_base() {
  echo feature >"$tmp/feature/clash.txt"
  git -C "$tmp/feature" add clash.txt
  git -C "$tmp/feature" commit -q -m clash
  git -C "$tmp/feature" push -q origin feature
  git -C "$tmp/feature" rev-parse HEAD >"$tmp/head"
  advance_base clash.txt
}

run_wait() {
  (cd "$tmp/feature" && "$skills/retro/scripts/wait-for-merge.sh" 7 --interval 0 "$@") >"$tmp/out" 2>&1
  echo $? >"$tmp/rc"
}
verify_cmd="touch $tmp/verified"
rc_is() { [ "$(cat "$tmp/rc")" = "$1" ]; }
polls_are() { [ "$(cat "$tmp/polls")" = "$1" ]; }
out_has() { grep -q "$1" "$tmp/out"; }
pushed_on_top_of_base() { git -C "$tmp/origin.git" merge-base --is-ancestor main feature; }
remote_head_unchanged() { [ "$(git -C "$tmp/origin.git" rev-parse feature)" = "$(cat "$tmp/head")" ]; }
verified() { [ -e "$tmp/verified" ]; }

for url in https://github.com/o/r https://forgejo.example.invalid/o/r; do
  setup "$url"
  printf 'open\nopen\nclosed\n' >"$tmp/states"
  run_wait
  check "$url on top of base: keeps waiting until closed (exit 1)" rc_is 1
  check "$url on top of base: polled three times" polls_are 3

  setup "$url"
  advance_base
  printf 'open\n' >"$tmp/states"
  run_wait
  check "$url behind base: exits 4" rc_is 4
  check "$url behind base: names PR and base" out_has "PR #7 is behind its base main"

  setup "$url"
  printf 'open\nmerged\n' >"$tmp/states"
  run_wait --verify "$verify_cmd"
  check "$url --verify, merged: exits 0" rc_is 0

  setup "$url"
  advance_base
  printf 'open\nopen\nclosed\n' >"$tmp/states"
  run_wait --verify "$verify_cmd"
  check "$url --verify, behind base: ran the verify command" verified
  check "$url --verify, behind base: pushed a head on top of the base" pushed_on_top_of_base
  check "$url --verify, behind base: kept waiting until closed (exit 1)" rc_is 1
  check "$url --verify, behind base: polled three times" polls_are 3

  setup "$url"
  conflict_with_base
  printf 'open\nopen\n' >"$tmp/states"
  run_wait --verify "$verify_cmd"
  check "$url --verify, conflict: exits 5" rc_is 5
  check "$url --verify, conflict: did not push" remote_head_unchanged
  check "$url --verify, conflict: names the conflicting file" out_has "conflict in clash.txt"
done

setup https://forgejo.example.invalid/o/r
advance_base
printf 'open\nclosed\n' >"$tmp/states"
run_wait --verify "$verify_cmd"
mergeable_called_for_pr() { [ "$(cat "$tmp/mergeable-args")" = "origin 7 $verify_cmd" ]; }
check "forgejo --verify, behind base: delegates to mergeable.sh origin <pr> <verify>" mergeable_called_for_pr

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  cat "$tmp/out"
  exit 1
}
echo "all checks passed"
