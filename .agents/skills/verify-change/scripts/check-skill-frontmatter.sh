#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

command -v yq >/dev/null || {
  echo "Skill frontmatter check needs yq (mikefarah/yq) on PATH: nix shell --inputs-from . nixpkgs#yq-go" >&2
  exit 1
}

failed=0
while IFS= read -r -d '' f; do
  if [ "$(head -n 1 "$f")" != "---" ]; then
    echo "❌ $f: no YAML frontmatter; start the file with a --- line" >&2
    failed=1
  elif ! err="$(yq --front-matter=extract -e 'tag == "!!map"' "$f" 2>&1 >/dev/null)"; then
    echo "❌ $f: frontmatter is not a valid YAML mapping: ${err}" >&2
    failed=1
  elif [ "$(yq --front-matter=extract '.description // "" | split("") | length' "$f")" -gt 1024 ]; then
    echo "❌ $f: description exceeds 1024 characters (the Agent Skills limit pi enforces); move detail into the body" >&2
    failed=1
  fi
done < <(git ls-files -z -- '*SKILL.md')

if [ "$failed" -ne 0 ]; then
  echo "Skill frontmatter check failed: strict YAML parsers such as pi's skip these skills. An unquoted value containing ': ' is the usual cause: wrap it in double quotes, or in single quotes (doubling any ') when it contains \"." >&2
  exit 1
fi
echo "Skill frontmatter check passed."
