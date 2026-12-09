#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

untracked=()
while IFS= read -r -d '' file; do
  untracked+=("$file")
done < <(git ls-files -z --others --exclude-standard)

if [ "${#untracked[@]}" -gt 0 ]; then
  for file in "${untracked[@]}"; do
    echo "  ${file}: untracked" >&2
  done
  echo "Untracked file check failed: ${#untracked[@]} file(s) are invisible to the flake build." >&2
  echo 'A flake build reads only git-tracked files, so this run did not build them. Run `git add -N <file>` for each file (intent-to-add), or add it to .gitignore.' >&2
  exit 1
fi
echo "Untracked file check passed."
