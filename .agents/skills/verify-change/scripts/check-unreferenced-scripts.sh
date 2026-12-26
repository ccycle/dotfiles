#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

scripts="$(git ls-files '.agents/skills/*/scripts/*' 'modules/agents/skills/*/scripts/*' | grep -v '\.test\.sh$')"
corpus="$(mktemp)"
trap 'rm -f "$corpus"' EXIT
git grep -n -I -F -f <(sed 's|.*/||' <<<"$scripts") -- . ':!design.md' ':!*/design.md' >"$corpus" || true

unreferenced=()
while IFS= read -r script; do
  name="$(basename "$script")"
  skill_dir="${script%%/scripts/*}"
  skill="$(basename "$skill_dir")"
  own_test="${script%/*}/${name%.*}.test.sh"
  esc_name="${name//./\\.}"
  tail='([^A-Za-z0-9_.-]|$)'
  by_path="skills/${skill}/scripts/${esc_name}${tail}"
  by_sibling="^${skill_dir//./\\.}/[^:]*:[0-9]+:(.*[^A-Za-z0-9_.-])?${esc_name}${tail}"
  callers="$(grep -F -- "$name" "$corpus" | grep -vE "^(${script//./\\.}|${own_test//./\\.}):" || true)"
  if grep -qE "${by_path}|${by_sibling}" <<<"$callers"; then continue; fi
  unreferenced+=("$script")
done <<<"$scripts"

if [ "${#unreferenced[@]}" -gt 0 ]; then
  for script in "${unreferenced[@]}"; do
    echo "  ${script}: no caller found" >&2
  done
  echo "Unreferenced script check failed: ${#unreferenced[@]} script(s) have no caller." >&2
  echo "Delete each script, or add its caller: a SKILL.md, another script, a .nix file, a workflow or a hook that runs it (its own file, its own test and design.md do not count)." >&2
  exit 1
fi
echo "Unreferenced script check passed."
