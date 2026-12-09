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

fake_agy="$tmp/fake-agy"
cat <<'EOF' >"$fake_agy"
#!/usr/bin/env bash
printf '%s\n' "$@"
EOF
chmod +x "$fake_agy"

fake_home="$tmp/home"
wt_dir="$fake_home/.herdr/worktrees/dotfiles/feat-x"
other_dir="$fake_home/other-project"
mkdir -p "$wt_dir/subdir" "$other_dir"

wt_real="$(cd "$wt_dir" && pwd -P)"
sub_real="$(cd "$wt_dir/subdir" && pwd -P)"

trusts_herdr_worktree() {
  local out
  out="$(cd "$wt_dir" && HOME="$fake_home" AGY_REAL_BIN="$fake_agy" bash "$here/agy-wrapper.sh" --model test)"
  [ "$(printf '%s\n' "$out" | sed -n '1p')" = "--settings" ] &&
    [ "$(printf '%s\n' "$out" | sed -n '2p')" = "$(jq -nc --arg p "$wt_real" '{trustedWorkspaces: [$p]}')" ] &&
    [ "$(printf '%s\n' "$out" | sed -n '3p')" = "--model" ] &&
    [ "$(printf '%s\n' "$out" | sed -n '4p')" = "test" ]
}
check "injects --settings trustedWorkspaces inside herdr worktree" trusts_herdr_worktree

trusts_herdr_worktree_subdir() {
  local out
  out="$(cd "$wt_dir/subdir" && HOME="$fake_home" AGY_REAL_BIN="$fake_agy" bash "$here/agy-wrapper.sh")"
  [ "$(printf '%s\n' "$out" | sed -n '1p')" = "--settings" ] &&
    [ "$(printf '%s\n' "$out" | sed -n '2p')" = "$(jq -nc --arg p "$sub_real" '{trustedWorkspaces: [$p]}')" ]
}
check "injects canonical cwd inside herdr worktree subdirectory" trusts_herdr_worktree_subdir

passthrough_outside_worktrees() {
  local out
  out="$(cd "$other_dir" && HOME="$fake_home" AGY_REAL_BIN="$fake_agy" bash "$here/agy-wrapper.sh" --version)"
  [ "$out" = "--version" ]
}
check "passes arguments unchanged outside herdr worktrees" passthrough_outside_worktrees

respects_explicit_settings_flag() {
  local out
  out="$(cd "$wt_dir" && HOME="$fake_home" AGY_REAL_BIN="$fake_agy" bash "$here/agy-wrapper.sh" --settings '{"model":"x"}')"
  [ "$(printf '%s\n' "$out" | sed -n '1p')" = "--settings" ] &&
    [ "$(printf '%s\n' "$out" | sed -n '2p')" = '{"model":"x"}' ] &&
    [ "$(printf '%s\n' "$out" | wc -l | tr -d ' ')" = "2" ]
}
check "does not inject --settings when caller already passed --settings" respects_explicit_settings_flag

respects_explicit_settings_equals() {
  local out
  out="$(cd "$wt_dir" && HOME="$fake_home" AGY_REAL_BIN="$fake_agy" bash "$here/agy-wrapper.sh" --settings='{"model":"x"}')"
  [ "$out" = '--settings={"model":"x"}' ]
}
check "does not inject --settings when caller passed --settings=..." respects_explicit_settings_equals

missing_binary_fails_with_hint() {
  ! (cd "$other_dir" && HOME="$fake_home" AGY_REAL_BIN="$tmp/nonexistent" bash "$here/agy-wrapper.sh" 2>"$tmp/err") &&
    grep -q 'agy-install' "$tmp/err"
}
check "missing agy binary fails with agy-install hint" missing_binary_fails_with_hint

exit "$failures"
