#!/usr/bin/env python3
import re
import sys
from pathlib import Path

RULES_HOME = "modules/agents/rules/home.nix"
SKILLS_HOME = "modules/agents/skills/home.nix"
AGENT_HOME_PREFIXES = {
    "claude": ".claude/",
    "cursor": ".cursor/",
    "pi": ".pi/agent/",
    "agy": ".gemini/",
    "opencode": ".config/opencode/",
}
SKILL_DIR_AGENTS = {
    ".claude/skills": ("claude",),
    ".agents/skills": ("pi", "opencode"),
    ".gemini/config/skills": ("agy",),
}
GAPS = {
    ("rules", "loop-engineering.md", "pi"): "pi reads one global ~/.pi/agent/AGENTS.md, already a symlink to rules.md; a second file needs a concatenated, store-built AGENTS.md, which loses live editing of the symlinked rules",
    ("skills", "targetDirs", "cursor"): "cursor-agent reads ~/.cursor/skills, and ~/.claude/skills only with its importClaudeSkills setting; adding .cursor/skills to targetDirs closes it, but would list each skill twice wherever that setting is on",
    ("rules", "loop-engineering.md", "agy"): "agy reads one global ~/.gemini/GEMINI.md, already a symlink to rules.md; a second file needs a concatenated, store-built GEMINI.md, which loses live editing of the symlinked rules",
}
RULE_LINK = re.compile(
    r'home\.file\."\$\{config\.home\.homeDirectory\}/([^"]+)"\.source\s*=\s*'
    r'config\.lib\.file\.mkOutOfStoreSymlink\s+"\$\{config\.custom\.dotfiles\.dir\}/modules/agents/rules/([^"]+)";'
)
OPENCODE_HOME = "modules/opencode/home.nix"
OPENCODE_RULE = re.compile(r'"\$\{config\.custom\.dotfiles\.dir\}/modules/agents/rules/([^"]+)"')


def agent_of(home_path, where):
    for agent, prefix in AGENT_HOME_PREFIXES.items():
        if home_path.startswith(prefix):
            return agent
    raise SystemExit(
        f"❌ {where} deploys to ~/{home_path}, which belongs to no agent in AGENT_HOME_PREFIXES of {__file__}: add the agent there."
    )


def rule_targets(root):
    text = (root / RULES_HOME).read_text()
    links = RULE_LINK.findall(text)
    if len(links) != text.count("home.file."):
        raise SystemExit(
            f"❌ {RULES_HOME} has a home.file entry that is not a mkOutOfStoreSymlink from modules/agents/rules/; "
            f"use that form or teach RULE_LINK in {__file__} the new one."
        )
    targets = {(source, agent_of(dest, RULES_HOME)) for dest, source in links}
    targets |= {(source, "opencode") for source in OPENCODE_RULE.findall((root / OPENCODE_HOME).read_text())}
    return targets


def skill_targets(root):
    block = re.search(r"targetDirs = \[(.*?)\];", (root / SKILLS_HOME).read_text(), re.S)
    if not block:
        raise SystemExit(f"❌ {SKILLS_HOME} has no targetDirs list; update skill_targets in {__file__} to read the new form.")
    dirs = re.findall(r'"([^"]+)"', block.group(1))
    unknown = [d for d in dirs if d not in SKILL_DIR_AGENTS]
    if unknown:
        raise SystemExit(f"❌ {SKILLS_HOME} targetDirs has {', '.join(unknown)}: add it to SKILL_DIR_AGENTS in {__file__}.")
    return {("skills", agent) for d in dirs for agent in SKILL_DIR_AGENTS[d]}


def main():
    root = Path(sys.argv[1])
    deployed = {("rules", source, agent) for source, agent in rule_targets(root)}
    deployed |= {(kind, "targetDirs", agent) for kind, agent in skill_targets(root)}
    claude_items = {(kind, name) for kind, name, agent in deployed if agent == "claude"}
    missing = {
        (kind, name, agent)
        for kind, name in claude_items
        for agent in AGENT_HOME_PREFIXES
        if (kind, name, agent) not in deployed
    }
    fix = {
        "rules": f"link it for that agent in {RULES_HOME}",
        "skills": f"add that agent's skills directory to targetDirs in {SKILLS_HOME}",
    }
    errors = [
        f"❌ {kind} {name} reaches Claude Code but not {agent}. Fix: {fix[kind]}; "
        f"if the user asked for Claude Code only or {agent} cannot read it, add {(kind, name, agent)!r} to GAPS in {__file__} with the reason."
        for kind, name, agent in sorted(missing - GAPS.keys())
    ]
    errors += [
        f"❌ GAPS in {__file__} lists {key!r}, which is {'deployed' if key in deployed else 'not deployed to Claude Code'}: remove the entry."
        for key in sorted(GAPS.keys() - missing)
    ]
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"✅ {len(claude_items)} Claude Code rules/skills target(s) reach every agent, except {len(GAPS)} gap(s) recorded with a reason.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
