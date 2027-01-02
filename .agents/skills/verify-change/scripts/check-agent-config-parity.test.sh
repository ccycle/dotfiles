#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../../.." && pwd)"
script="$here/check-agent-config-parity.py"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

for f in modules/agents/rules/home.nix modules/agents/skills/home.nix modules/opencode/home.nix; do
  mkdir -p "$work/$(dirname "$f")"
  cp "$repo/$f" "$work/$f"
done
rules="$work/modules/agents/rules/home.nix"
skills="$work/modules/agents/skills/home.nix"
opencode="$work/modules/opencode/home.nix"
cp "$rules" "$work/rules.orig"
cp "$skills" "$work/skills.orig"
cp "$opencode" "$work/opencode.orig"

check() {
  local name="$1" expected="$2" pattern="$3"
  python3 "$script" "$work" >"$work/out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ] && grep -q -- "$pattern" "$work/out"; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected with '$pattern', got $actual"
    cat "$work/out"
    failures=$((failures + 1))
  fi
}

restore() {
  cp "$work/rules.orig" "$rules"
  cp "$work/skills.orig" "$skills"
  cp "$work/opencode.orig" "$opencode"
}

check "repository state passes" 0 "gap(s) recorded with a reason"

perl -0pi -e 's|\}\n\z|  home.file."\$\{config.home.homeDirectory\}/.claude/rules/new-rule.md".source =\n    config.lib.file.mkOutOfStoreSymlink "\$\{config.custom.dotfiles.dir\}/modules/agents/rules/new-rule.md";\n}\n|' "$rules"
check "Claude-only rules file fails and names the fix" 1 "rules new-rule.md reaches Claude Code but not cursor. Fix: link it for that agent in"
restore

perl -0pi -e 's|"\.gemini/config/skills" # Antigravity CLI \(agy\)\n||' "$skills"
check "skills target dropped for agy fails and names the fix" 1 "skills targetDirs reaches Claude Code but not agy. Fix: add that agent's skills directory to targetDirs"
restore

perl -0pi -e 's|\n      \+\+ \[ "\$\{config.custom.dotfiles.dir\}/modules/agents/rules/loop-engineering.md" \]||' "$opencode"
check "rule dropped from opencode instructions fails" 1 "loop-engineering.md reaches Claude Code but not opencode"
restore

perl -0pi -e 's|"\.agents/skills" # Pi, opencode|".agents/skills" # Pi, opencode\n    ".cursor/skills"|' "$skills"
check "unknown skills directory names the fix" 1 "add it to SKILL_DIR_AGENTS"
restore

perl -0pi -e 's|\}\n\z|  home.file."\$\{config.home.homeDirectory\}/.pi/agent/AGENTS.md".text = "x";\n}\n|' "$rules"
check "unparsed home.file form fails" 1 "teach RULE_LINK"
restore

perl -0pi -e 's|\}\n\z|  home.file."\$\{config.home.homeDirectory\}/.gemini/loop-engineering.md".source =\n    config.lib.file.mkOutOfStoreSymlink "\$\{config.custom.dotfiles.dir\}/modules/agents/rules/loop-engineering.md";\n}\n|' "$rules"
check "stale gap entry fails" 1 "lists ('rules', 'loop-engineering.md', 'agy'), which is deployed: remove the entry"
restore

exit "$failures"
