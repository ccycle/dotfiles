#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 2 ] || [ -z "$1" ]; then
  echo "usage: link-skills.sh <dotfiles-dir> <target-dir>..." >&2
  exit 2
fi

source_dir="$1/modules/agents/skills"
shift
if [ ! -d "$source_dir" ]; then
  echo "link-skills: $source_dir does not exist" >&2
  exit 1
fi

for target_dir in "$@"; do
  mkdir -p "$target_dir"

  for link in "$target_dir"/*; do
    [ -L "$link" ] || continue
    resolved="$(readlink "$link")"
    if [[ $resolved == "$source_dir/"* && ! -e $link ]]; then
      rm "$link"
    fi
  done

  for skill_md in "$source_dir"/*/SKILL.md; do
    [ -f "$skill_md" ] || continue
    skill_dir="$(dirname "$skill_md")"
    link="$target_dir/$(basename "$skill_dir")"
    if [ -L "$link" ]; then
      resolved="$(readlink "$link")"
      [ "$resolved" = "$skill_dir" ] && continue
      if [[ $resolved != "$source_dir/"* ]]; then
        echo "link-skills: leaving $link, it points to $resolved" >&2
        continue
      fi
    elif [ -e "$link" ]; then
      echo "link-skills: leaving $link, it is not a symlink" >&2
      continue
    fi
    ln -sfn "$skill_dir" "$link"
  done
done
