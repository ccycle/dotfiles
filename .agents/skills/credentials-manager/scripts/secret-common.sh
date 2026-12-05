die() {
  echo "Error: $*" >&2
  exit 1
}

key_index() {
  jq -rn --arg k "$1" '$k | split(".") | map("[" + tojson + "]") | join("")'
}

require_clean_tree_unless() {
  local allow_dirty="$1"
  if ! git diff --quiet -- . ':!.local' || ! git diff --cached --quiet -- . ':!.local'; then
    if [ "${allow_dirty}" -ne 1 ]; then
      echo "Working tree has uncommitted changes:" >&2
      git status --short >&2
      die "commit would not be atomic; pass --allow-dirty to proceed anyway"
    fi
  fi
}
