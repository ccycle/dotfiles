#!/usr/bin/env bash
set -euo pipefail

path="${1:?usage: backup.sh <path>}"
stem="$path.backup.$(date +%Y%m%dT%H%M%S)"
destination="$stem"
counter=0
while [ -e "$destination" ] || [ -L "$destination" ]; do
  counter=$((counter + 1))
  destination="$stem-$counter"
done
mv -- "$path" "$destination"
