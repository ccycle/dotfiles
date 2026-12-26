#!/usr/bin/env bash
set -uo pipefail

source_script="$(cd "$(dirname "$0")" && pwd)/check.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
work="$(cd "$work" && pwd -P)"

scripts="$work/repo/.agents/skills/verify-change/scripts"
mkdir -p "$scripts" "$work/repo/sub" "$work/bin"
cp "$source_script" "$scripts/check.sh"
printf '#!/bin/sh\n' >"$scripts/check-untracked-files.sh"
touch "$work/repo/at-root.nix"

cat >"$work/bin/nix" <<'STUB'
#!/bin/sh
case "$*" in
*currentSystem*) echo aarch64-darwin ;;
*) pwd -P >"$STUB_OUT/structure-cwd"; exit 1 ;;
esac
STUB
cat >"$work/bin/nix-instantiate" <<'STUB'
#!/bin/sh
printf '%s\n' "$@" >"$STUB_OUT/parsed"
STUB
chmod +x "$work/bin/nix" "$work/bin/nix-instantiate" "$scripts/check.sh" "$scripts/check-untracked-files.sh"

cd "$work/repo/sub" || exit 1
STUB_OUT="$work" PATH="$work/bin:$PATH" ../.agents/skills/verify-change/scripts/check.sh --no-build >"$work/out" 2>&1

if grep -qx './at-root.nix' "$work/parsed" && [ "$(cat "$work/structure-cwd")" = "$work/repo" ]; then
  echo "ok   syntax and structure checks cover the repo root when run from a subdirectory"
else
  echo "FAIL checks did not run from the repo root"
  cat "$work/out"
  exit 1
fi
