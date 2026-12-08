#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LINK_SKILLS="$SUITE_DIR/../../skills/link-skills.sh"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

dotfiles="$scratch/dotfiles"
skills="$dotfiles/modules/agents/skills"
target="$scratch/home/.claude/skills"
elsewhere="$scratch/elsewhere"
mkdir -p "$skills/alpha" "$skills/beta" "$skills/no-skill-md" "$elsewhere/foreign" "$target/real-dir"
touch "$skills/alpha/SKILL.md" "$skills/beta/SKILL.md" "$skills/README.md"
ln -s "$elsewhere/foreign" "$target/foreign"
ln -s "$skills/removed" "$target/removed"

fail() {
  echo "FAIL $1" >&2
  exit 1
}

run() { "$LINK_SKILLS" "$dotfiles" "$target" 2>"$scratch/stderr"; }

run
[ "$(readlink "$target/alpha")" = "$skills/alpha" ] || fail "alpha is not linked to the checkout"
[ "$(readlink "$target/beta")" = "$skills/beta" ] || fail "beta is not linked to the checkout"
echo "ok links every directory with SKILL.md"

[ ! -e "$target/no-skill-md" ] && [ ! -L "$target/no-skill-md" ] || fail "linked a directory without SKILL.md"
[ ! -e "$target/README.md" ] && [ ! -L "$target/README.md" ] || fail "linked a plain file"
echo "ok ignores entries without SKILL.md"

[ ! -L "$target/removed" ] || fail "kept a dangling link into the checkout"
echo "ok prunes dangling links into the checkout"

[ "$(readlink "$target/foreign")" = "$elsewhere/foreign" ] || fail "touched a link that points elsewhere"
[ -d "$target/real-dir" ] && [ ! -L "$target/real-dir" ] || fail "touched a real directory"
echo "ok leaves foreign links and real directories alone"

mkdir "$skills/gamma" && touch "$skills/gamma/SKILL.md"
rm -r "$skills/beta"
run
[ "$(readlink "$target/gamma")" = "$skills/gamma" ] || fail "new skill not linked"
[ ! -L "$target/beta" ] || fail "deleted skill not pruned"
echo "ok follows skills added and removed in the checkout"

before="$(ls -l "$target")"
run
[ "$before" = "$(ls -l "$target")" ] || fail "second run changed the target"
echo "ok idempotent"

rm "$target/alpha" && mkdir "$target/alpha"
run
[ -d "$target/alpha" ] && [ ! -L "$target/alpha" ] || fail "replaced a real directory"
grep -q "alpha" "$scratch/stderr" || fail "no warning for the skipped real directory"
echo "ok warns and skips a non-symlink at a skill path"

if "$LINK_SKILLS" "" "$target" 2>/dev/null; then fail "accepted an empty dotfiles dir"; fi
echo "ok rejects an empty dotfiles dir"
