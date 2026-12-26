#!/usr/bin/env bash
set -euo pipefail

repo_root="$(CDPATH='' cd -- "$(dirname -- "$0")/../../../.." && pwd)"

HERDR_SRC="$repo_root/modules/herdr" perl -pe '
  s{\$HOME/\.config/herdr/scripts/([\w.-]+)}{ -f "$ENV{HERDR_SRC}/$1" ? "HERDR_BIN_PATH=\$(command -v herdr) $ENV{HERDR_SRC}/$1" : $& }ge
' "$repo_root/modules/herdr/config.toml"
