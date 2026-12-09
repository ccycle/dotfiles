#!/usr/bin/env bash
set -euo pipefail

exec python3 -c '
import fnmatch
import json
import os
import sys

PROTECTED_PATTERNS = ("flake.lock", "secrets*.yaml", "secrets*.yml", "secrets*.json")

payload = json.load(sys.stdin)
if payload.get("tool_name") not in ("Edit", "Write"):
    sys.exit(0)

file_path = payload.get("tool_input", {}).get("file_path", "")
basename = os.path.basename(file_path)

if any(fnmatch.fnmatchcase(basename, pat) for pat in PROTECTED_PATTERNS):
    json.dump(
        {
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": (
                    f"{basename} is a manually-managed file. Do not edit it directly. "
                    "Use the appropriate tool (nix flake update, sops, etc.) instead."
                ),
            }
        },
        sys.stdout,
    )
'
