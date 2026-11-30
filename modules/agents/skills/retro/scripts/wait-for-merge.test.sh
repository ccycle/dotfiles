#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
tmp="$(cd "$tmp" && pwd -P)"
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
jq -nr --arg s "$state" --arg h "$(cat "$STUB_DIR/head")" \
  '{state: ($s | ascii_upcase), baseRefName: "main", headRefOid: $h}' | jq -r "$q"
EOF
cat >"$tmp/bin/curl" <<'EOF'
#!/usr/bin/env bash
n=$(($(cat "$STUB_DIR/polls") + 1))
echo "$n" >"$STUB_DIR/polls"
state=$(sed -n "${n}p" "$STUB_DIR/states")
jq -n --arg s "$state" --arg h "$(cat "$STUB_DIR/head")" \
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
  git -C "$tmp/feature" commit -q --allow-empty -m feature
  git -C "$tmp/feature" push -q origin feature
  git -C "$tmp/feature" rev-parse HEAD >"$tmp/head"
  echo 0 >"$tmp/polls"
}

advance_base() {
  git clone -q "$tmp/origin.git" "$tmp/other"
  git -C "$tmp/other" commit -q --allow-empty -m "base moved"
  git -C "$tmp/other" push -q origin main
}

run_wait() {
  (cd "$tmp/feature" && "$here/wait-for-merge.sh" 7 --interval 0) >"$tmp/out" 2>&1
  echo $? >"$tmp/rc"
}
rc_is() { [ "$(cat "$tmp/rc")" = "$1" ]; }
polls_are() { [ "$(cat "$tmp/polls")" = "$1" ]; }
out_has() { grep -q "$1" "$tmp/out"; }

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
done

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  cat "$tmp/out"
  exit 1
}
echo "all checks passed"
