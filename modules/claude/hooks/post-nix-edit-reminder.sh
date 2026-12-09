#!/usr/bin/env bash
set -euo pipefail

exec python3 -c '
import json, sys
p = json.load(sys.stdin)
if p.get("tool_name") in ("Edit", "Write") and p.get("tool_input", {}).get("file_path", "").endswith(".nix"):
    print("Nix file modified. Run /verify-change before committing to check syntax, linting, and build dry-run.")
'
