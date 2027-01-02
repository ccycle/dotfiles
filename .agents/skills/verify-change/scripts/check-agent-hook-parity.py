#!/usr/bin/env python3
import ast
import json
import re
import sys
from pathlib import Path

CLAUDE_SETTINGS = "modules/claude/settings.json"
ADAPTER = "modules/claude/hooks/agent-pre-tool-use.py"
OTHER_AGENT_HOOK_FILES = (
    "modules/antigravity-cli/hooks.json",
    "modules/pi/herdr-guards.ts",
    "modules/opencode/herdr-guards.js",
)
CLAUDE_ONLY = {
    "rm-rf-tmp-guard.py": "emits only allow decisions that skip Claude Code's permission prompt; the adapter forwards deny only, and the other agents take no allow from a hook",
    "protect-critical-files.sh": "a shell script; the adapter runs guards with python3, so it must become a .py guard before it can join the adapter",
    "block-secret-screen-reads.py": "blocks with exit 2 and stderr instead of a deny decision; the adapter would report that as a guard failure, so it needs a deny-JSON output before it can join the adapter",
    "herdr-agent-state.sh": "written by herdr's Claude integration; herdr installs its own integration for each other agent",
    "closing-question-guard.py": "a Stop hook keyed on Claude Code's AskUserQuestion tool and stop_hook_active flag; the adapter runs before a tool call only, so the other agents rely on the rule text (see modules/claude/design.md)",
    "register-new-pr.py": "a PostToolUse hook; the adapter and the other agents' shims run before a tool call only",
}
HOOK_SCRIPT = re.compile(r"/\.claude/hooks/([\w.-]+\.(?:py|sh))")


def wired_claude_hooks(root):
    settings = json.loads((root / CLAUDE_SETTINGS).read_text())
    commands = [
        hook["command"]
        for groups in settings["hooks"].values()
        for group in groups
        for hook in group["hooks"]
    ]
    return {name for command in commands for name in HOOK_SCRIPT.findall(command)}


def adapter_guards(root):
    tree = ast.parse((root / ADAPTER).read_text())
    for node in tree.body:
        if isinstance(node, ast.Assign) and any(getattr(t, "id", None) == "GUARDS" for t in node.targets):
            return set(ast.literal_eval(node.value))
    raise SystemExit(f"❌ {ADAPTER} has no top-level GUARDS tuple; update {__file__} to read the adapter's guard list.")


def main():
    root = Path(sys.argv[1])
    wired = wired_claude_hooks(root)
    other_configs = [(root / path).read_text() for path in OTHER_AGENT_HOOK_FILES]
    shared = adapter_guards(root) | {
        name for name in wired if all(name in config for config in other_configs)
    }
    errors = [
        f"❌ {name} is wired in {CLAUDE_SETTINGS} but no other agent runs it. "
        f"Add it to GUARDS in {ADAPTER} (or wire it in each of {', '.join(OTHER_AGENT_HOOK_FILES)}); "
        f"if the user asked for Claude Code only or no other agent can support it, add it to CLAUDE_ONLY in {__file__} with the reason."
        for name in sorted(wired - shared - CLAUDE_ONLY.keys())
    ]
    errors += [
        f"❌ CLAUDE_ONLY in {__file__} lists {name}, which is {'shared with the other agents' if name in shared else 'not wired in ' + CLAUDE_SETTINGS}: remove the entry."
        for name in sorted(CLAUDE_ONLY.keys() & (shared | (CLAUDE_ONLY.keys() - wired)))
    ]
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"✅ {len(wired)} Claude Code hook(s): {len(wired & shared)} shared, {len(wired & CLAUDE_ONLY.keys())} Claude-only with a reason.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
