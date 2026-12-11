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

args_are() {
  local out="$1"
  shift
  [ "$out" = "$(printf '%s\n' "$@")" ]
}

wrapper() {
  local dir="$1"
  shift
  (cd "$dir" && HOME="$fake_home" AGY_REAL_BIN="$fake_agy" bash "$here/agy-wrapper.sh" "$@")
}

trusts_herdr_worktree() {
  args_are "$(wrapper "$wt_dir" --model test)" \
    --add-dir /nix/store --add-dir /run/current-system --settings "$(jq -nc --arg p "$wt_real" '{trustedWorkspaces: [$p]}')" --model test
}
check "injects --settings trustedWorkspaces inside herdr worktree" trusts_herdr_worktree

trusts_herdr_worktree_subdir() {
  args_are "$(wrapper "$wt_dir/subdir")" \
    --add-dir /nix/store --add-dir /run/current-system --settings "$(jq -nc --arg p "$sub_real" '{trustedWorkspaces: [$p]}')"
}
check "injects canonical cwd inside herdr worktree subdirectory" trusts_herdr_worktree_subdir

adds_nix_dirs_outside_worktrees() {
  args_are "$(wrapper "$other_dir" --version)" --add-dir /nix/store --add-dir /run/current-system --version
}
check "adds Nix store and system profile to the sandbox outside herdr worktrees" adds_nix_dirs_outside_worktrees

respects_explicit_settings_flag() {
  args_are "$(wrapper "$wt_dir" --settings '{"model":"x"}')" --add-dir /nix/store --add-dir /run/current-system --settings '{"model":"x"}'
}
check "does not inject --settings when caller already passed --settings" respects_explicit_settings_flag

respects_explicit_settings_equals() {
  args_are "$(wrapper "$wt_dir" --settings='{"model":"x"}')" --add-dir /nix/store --add-dir /run/current-system '--settings={"model":"x"}'
}
check "does not inject --settings when caller passed --settings=..." respects_explicit_settings_equals

missing_binary_fails_with_hint() {
  ! (cd "$other_dir" && HOME="$fake_home" AGY_REAL_BIN="$tmp/nonexistent" bash "$here/agy-wrapper.sh" 2>"$tmp/err") &&
    grep -q 'agy-install' "$tmp/err"
}
check "missing agy binary fails with agy-install hint" missing_binary_fails_with_hint

exit "$failures"
