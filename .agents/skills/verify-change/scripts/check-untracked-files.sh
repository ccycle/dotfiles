#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

untracked=()
while IFS= read -r -d '' file; do
  untracked+=("$file")
done < <(git ls-files -z --others --exclude-standard)

hidden=()
while IFS= read -r -d '' file; do
  rule="$(git check-ignore -v --no-index -- "$file")" || continue
  rule="${rule%%$'\t'*}"
  [[ "${rule#*:*:}" == '!'* ]] || hidden+=("${file}: ignored by ${rule}")
done < <(git ls-files -z --others --exclude-per-directory=.gitignore -- \
  .agents .forgejo docs home-files hooks modules tests utils \
  ':(exclude,glob)**/.DS_Store' ':(exclude,glob)**/*~' ':(exclude,glob)**/*.swp' \
  ':(exclude,glob)**/result' ':(exclude,glob)**/result-*')

if [ "${#untracked[@]}" -gt 0 ]; then
  for file in "${untracked[@]}"; do
    echo "  ${file}: untracked" >&2
  done
  echo "Untracked file check failed: ${#untracked[@]} file(s) are invisible to the flake build." >&2
  echo 'A flake build reads only git-tracked files, so this run did not build them. Run `git add -N <file>` for each file (intent-to-add), or add it to .gitignore.' >&2
fi
if [ "${#hidden[@]}" -gt 0 ]; then
  printf '  %s\n' "${hidden[@]}" >&2
  echo "Untracked file check failed: ${#hidden[@]} file(s) are hidden by an ignore rule outside this repository, so \`git add -A\` leaves them out of the commit." >&2
  echo "Rename each file, or un-ignore it with a \`!<pattern>\` line in the repository's .gitignore." >&2
fi
[ "$((${#untracked[@]} + ${#hidden[@]}))" -eq 0 ] || exit 1
echo "Untracked file check passed."
