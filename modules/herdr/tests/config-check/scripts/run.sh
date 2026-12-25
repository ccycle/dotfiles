#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(git -C "$SUITE_DIR" rev-parse --show-toplevel)"
CHECK="$REPO_ROOT/.agents/skills/verify-change/scripts/check-herdr-config.sh"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

"$CHECK" "$REPO_ROOT/modules/herdr/config.toml"

expect_rejection() {
  local name="$1" config="$2" must_mention="$3" out
  printf '%s\n' "$config" >"$scratch/$name.toml"
  if out="$("$CHECK" "$scratch/$name.toml" 2>&1)"; then
    echo "FAIL $name: check accepted a bad config" >&2
    exit 1
  fi
  if ! grep -q -- "$must_mention" <<<"$out"; then
    echo "FAIL $name: output does not mention '$must_mention':" >&2
    echo "$out" >&2
    exit 1
  fi
  echo "ok $name"
}

expect_rejection misspelled-key $'[ui]\nsidebar_start_collapsedX = true' sidebar_start_collapsedX
expect_rejection wrong-type $'[ui]\nsidebar_width = "wide"' sidebar_width
expect_rejection undescribed-command $'[ui]\nprompt_new_tab_name = false\n[ui.toast]\ndelivery = "herdr"\n[[keys.command]]\nkey = "prefix+z"\ntype = "shell"\ncommand = "true"' 'has no description'
expect_rejection auto-title-prompt $'[ui]\nprompt_new_tab_name = true\n[ui.toast]\ndelivery = "herdr"' 'auto-title'
expect_rejection silent-toasts $'[ui]\nprompt_new_tab_name = false' 'ui.toast.delivery'
