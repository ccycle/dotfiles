#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: dispatch.sh --name <branch> --prompt-file <path> --base <ref> --kind <kind> [--model <id>]

Create a herdr worktree on a new branch <branch> cut from <ref>, start a
<kind> agent in it (see `herdr agent start --help` for kinds), and send it the
prompt in <path>. Does not wait for the agent.

  --model <id>  Forwarded to the agent CLI as `--model <id>`.
                Omit it to use the agent CLI's own default.
EOF
}

die() {
  printf 'dispatch: %s\n' "$*" >&2
  exit 1
}

name='' prompt_file='' base='' kind='' model=''
while [ $# -gt 0 ]; do
  case "$1" in
  --name) name=${2:?--name needs a value} ;;
  --prompt-file) prompt_file=${2:?--prompt-file needs a value} ;;
  --base) base=${2:?--base needs a value} ;;
  --kind) kind=${2:?--kind needs a value} ;;
  --model) model=${2:?--model needs a value} ;;
  -h | --help)
    usage
    exit 0
    ;;
  *)
    usage >&2
    die "unknown argument: $1"
    ;;
  esac
  shift 2
done

for v in name prompt_file base kind; do
  [ -n "${!v}" ] || die "--${v//_/-} is required"
done
[[ $name =~ ^[a-z][a-z0-9_-]{0,31}$ ]] ||
  die "--name must start with a lowercase letter and contain only lowercase letters, digits, '-' or '_' (1-32 characters; got ${#name}): $name"
[ -s "$prompt_file" ] || die "prompt file is missing or empty: $prompt_file"
[ "${HERDR_ENV:-}" = 1 ] || die "not running inside Herdr (HERDR_ENV is not 1)"

main_checkout=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
pane_id=$(herdr worktree create --cwd "$main_checkout" --base "$base" \
  --branch "$name" --no-focus --json | jq -er '.result.root_pane.pane_id')

agent_args=()
[ "$kind" != opencode ] || agent_args+=(--auto)
[ -z "$model" ] || agent_args+=(--model "$model")
herdr agent start "$name" --kind "$kind" --pane "$pane_id" ${agent_args[@]+-- "${agent_args[@]}"}

herdr agent prompt "$name" "$(cat "$prompt_file")"
printf 'Dispatched %s (base %s, kind %s) in pane %s\n' "$name" "$base" "$kind" "$pane_id"
