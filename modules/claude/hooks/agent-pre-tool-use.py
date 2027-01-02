#!/usr/bin/env python3
import json
import os
import subprocess
import sys

HOOKS_DIR = os.path.dirname(os.path.abspath(__file__))
GUARDS = ("top-workspace-guard.py", "main-checkout-edit-guard.py", "one-pr-guard.py", "git-discard-guard.py")
AGENT_TOOLS = {
    "antigravity": {
        "command": {"run_command": ("CommandLine", "Cwd")},
        "file": {
            "write_file", "edit_file", "write_to_file", "replace_file_content", "multi_replace_file_content",
            "create_file", "delete_file", "rename_file", "apply_patch", "edit_notebook", "notebook_edit",
        },
    },
    "pi": {"command": {"bash": ("command", None)}, "file": {"write", "edit"}},
    "opencode": {"command": {"shell": ("command", "workdir")}, "file": {"write", "edit", "patch"}},
}
PATH_KEY_SUFFIXES = ("path", "file")
UNRECOGNIZED_TARGET = "<file named by unrecognized arguments>"


def claude_payloads(tools, payload):
    tool, args, cwd = payload["toolCall"]["name"], payload["toolCall"].get("args") or {}, payload["cwd"]
    if tool in tools["command"]:
        command_key, cwd_key = tools["command"][tool]
        return [{"tool_name": "Bash", "tool_input": {"command": args[command_key]}, "cwd": args.get(cwd_key) or cwd}]
    if tool not in tools["file"]:
        return []
    paths = [
        value for key, value in args.items()
        if isinstance(value, str) and value and key.lower().endswith(PATH_KEY_SUFFIXES)
    ]
    return [{"tool_name": "Write", "tool_input": {"file_path": path}, "cwd": cwd} for path in paths or [UNRECOGNIZED_TARGET]]


def deny_reason(claude_payload):
    for guard in GUARDS:
        result = subprocess.run(
            [sys.executable, os.path.join(HOOKS_DIR, guard)],
            input=json.dumps(claude_payload),
            capture_output=True,
            text=True,
        )
        if result.returncode != 0:
            return f"{guard} failed (exit {result.returncode}): {result.stderr.strip()}"
        if result.stdout.strip():
            output = json.loads(result.stdout)["hookSpecificOutput"]
            if output["permissionDecision"] == "deny":
                return output["permissionDecisionReason"]
    return None


def main():
    try:
        tools = AGENT_TOOLS[sys.argv[1]]
        reasons = filter(None, map(deny_reason, claude_payloads(tools, json.load(sys.stdin))))
        reason = next(reasons, None)
    except (IndexError, KeyError, ValueError, TypeError, OSError) as error:
        reason = f"Could not check this tool call against the herdr guards ({type(error).__name__}: {error})."
    if reason:
        json.dump({"decision": "deny", "reason": reason}, sys.stdout)


if __name__ == "__main__":
    main()
