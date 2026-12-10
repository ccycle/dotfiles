#!/usr/bin/env python3
import json
import os
import subprocess
import sys

HOOKS_DIR = os.path.dirname(os.path.abspath(__file__))
GUARDS = ("top-workspace-guard.py", "main-checkout-edit-guard.py")
COMMAND_TOOLS = {"run_command"}
FILE_TOOLS = {
    "write_file", "edit_file", "write_to_file", "replace_file_content", "multi_replace_file_content",
    "create_file", "delete_file", "rename_file", "apply_patch", "edit_notebook", "notebook_edit",
}
PATH_KEY_SUFFIXES = ("path", "file")
UNRECOGNIZED_TARGET = "<file named by unrecognized arguments>"


def claude_payloads(payload):
    tool, args, cwd = payload["toolCall"]["name"], payload["toolCall"].get("args") or {}, payload["cwd"]
    if tool in COMMAND_TOOLS:
        return [{"tool_name": "Bash", "tool_input": {"command": args["CommandLine"]}, "cwd": args.get("Cwd") or cwd}]
    if tool not in FILE_TOOLS:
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
        reasons = filter(None, map(deny_reason, claude_payloads(json.load(sys.stdin))))
        reason = next(reasons, None)
    except (KeyError, ValueError, TypeError, OSError) as error:
        reason = f"Could not check this tool call against the herdr guards ({type(error).__name__}: {error})."
    if reason:
        json.dump({"decision": "deny", "reason": reason}, sys.stdout)


if __name__ == "__main__":
    main()
