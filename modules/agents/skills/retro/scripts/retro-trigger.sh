#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: retro-trigger.sh [--dry-run]

For every herdr worktree under ~/.herdr/worktrees whose branch has a merged
Forgejo PR, send /retro to the worktree's Claude session once:

  agent idle or done   prompt it with /retro
  agent busy           leave it for the next run
  no agent             resume the worktree's latest Claude session
                       (claude --resume) in its pane, then prompt /retro

A worktree whose session shows no friction is recorded without firing: no
tool errors, no interrupts, no user reply after the kickoff prompt, and no
failed CI run on the branch or its PR.

Fired worktrees are recorded in ~/.local/state/retro-trigger/fired and never
fired again. The first run, when that file does not exist yet, records every
already-merged worktree without firing, so only later merges trigger a retro.
--dry-run prints the action for each worktree and records nothing.
EOF
}

dry_run=false
case "${1:-}" in
"") ;;
--dry-run) dry_run=true ;;
-h | --help)
  usage
  exit 0
  ;;
*)
  usage >&2
  exit 1
  ;;
esac

state_dir="$HOME/.local/state/retro-trigger"
fired="$state_dir/fired"
seeding=false
[ -f "$fired" ] || seeding=true
$dry_run || { mkdir -p "$state_dir" && touch "$fired"; }

log() { printf '%s %s\n' "$(date '+%F %T')" "$*"; }

declare -A merged_by_api=()
merged_branches() {
  local api=$1
  if [ -z "${merged_by_api[$api]+x}" ]; then
    merged_by_api[$api]=$(/usr/bin/curl -fsS "$api/pulls?state=closed&sort=recentupdate&limit=50" |
      jq -r '.[] | select(.merged) | "\(.head.label) \(.number)"')
  fi
  printf '%s\n' "${merged_by_api[$api]}"
}

declare -A failed_refs_by_api=()
failed_ci_runs() {
  local api=$1 branch=$2 pr=$3
  if [ -z "${failed_refs_by_api[$api]+x}" ]; then
    failed_refs_by_api[$api]=$(/usr/bin/curl -fsS "$api/actions/runs?status=failure" |
      jq -r '.workflow_runs[].prettyref')
  fi
  printf '%s\n' "${failed_refs_by_api[$api]}" | grep -cxF -e "$branch" -e "#$pr" || true
}

session_friction() {
  jq -rs '
    [.[] | select(.type == "user" and (.isMeta | not)) | .message.content
      | if type == "string" then [{type: "text", text: .}] else . end | .[]]
    | [ (map(select(.type == "tool_result" and .is_error == true)) | length),
        (map(select(.type == "text" and (.text | startswith("[Request interrupted")))) | length),
        (map(select(.type == "text")) | .[1:] | map(select(.text | test("^\\s*(<|\\[Request interrupted)") | not)) | length) ]
    | @tsv' "$1"
}

forgejo_api() {
  local url
  url=$(git -C "$1" remote get-url origin 2>/dev/null) || return 1
  url=${url%.git}
  local host=${url%/*/*}
  case "$host" in https://*) ;; *) return 1 ;; esac
  printf '%s/api/v1/repos/%s\n' "$host" "${url#"$host"/}"
}

latest_claude_session() {
  local dir
  dir="$HOME/.claude/projects/$(printf '%s' "$1" | tr '/.' '--')"
  local f
  # shellcheck disable=SC2012 # session ids are UUIDs, so ls output is safe to parse
  f=$(ls -t "$dir"/*.jsonl 2>/dev/null | head -1) || true
  [ -n "$f" ] || return 1
  basename "$f" .jsonl
}

fire() {
  local wt=$1 api=$2 branch=$3 pr=$4 pane agent status session file errors interrupts replies ci
  pane=$(herdr pane list | jq -c --arg wt "$wt" \
    '[.result.panes[] | select(.cwd == $wt)] | (map(select(.agent != null)) + map(select(.agent == null))) | first // empty')
  agent=$(jq -r '.agent // empty' <<<"${pane:-null}")
  status=$(jq -r '.agent_status // empty' <<<"${pane:-null}")

  if [ -n "$agent" ]; then
    case "$status" in
    idle | done) ;;
    *)
      log "defer $wt: $agent is $status"
      return 1
      ;;
    esac
  fi

  session=$(jq -r '.agent_session.value // empty' <<<"${pane:-null}")
  if [ -z "$session" ] && ! session=$(latest_claude_session "$wt"); then
    log "skip $wt: no Claude session"
    return 0
  fi
  file="$HOME/.claude/projects/$(printf '%s' "$wt" | tr '/.' '--')/$session.jsonl"
  ci=$(failed_ci_runs "$api" "$branch" "$pr")
  if [ -f "$file" ]; then
    IFS=$'\t' read -r errors interrupts replies < <(session_friction "$file")
    if [ "$errors$interrupts$replies$ci" = 0000 ]; then
      log "quiet $wt: no friction, not firing"
      return 0
    fi
    log "friction $wt: errors=$errors interrupts=$interrupts replies=$replies ci_failures=$ci"
  fi

  if [ -n "$agent" ]; then
    log "prompt $wt: $agent in $(jq -r .pane_id <<<"$pane")"
    $dry_run || herdr agent prompt "$(jq -r .pane_id <<<"$pane")" "/retro" >/dev/null
    return 0
  fi

  if [ -n "$pane" ]; then
    pane=$(jq -r .pane_id <<<"$pane")
  elif $dry_run; then
    pane="<reopened workspace>"
  else
    pane=$(herdr worktree open --path "$wt" --no-focus --json | jq -er '.result.root_pane.pane_id')
  fi
  log "resume $wt: session $session in $pane"
  $dry_run && return 0
  herdr agent start "$(basename "$wt")" --kind claude --pane "$pane" -- --resume "$session" >/dev/null
  herdr agent prompt "$pane" "/retro" >/dev/null
}

for wt in "$HOME"/.herdr/worktrees/*/*; do
  [ -e "$wt/.git" ] || continue
  [ -f "$fired" ] && grep -qxF "$wt" "$fired" && continue
  branch=$(git -C "$wt" branch --show-current) || continue
  case "$branch" in "" | main | master) continue ;; esac
  api=$(forgejo_api "$wt") || continue
  pr=$(merged_branches "$api" | awk -v b="$branch" '$1 == b { print $2; exit }')
  [ -n "$pr" ] || continue
  if $seeding; then
    log "seed $wt"
    $dry_run || printf '%s\n' "$wt" >>"$fired"
    continue
  fi
  if fire "$wt" "$api" "$branch" "$pr" && ! $dry_run; then
    printf '%s\n' "$wt" >>"$fired"
  fi
done
