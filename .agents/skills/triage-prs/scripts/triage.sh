#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
rebase_push="$(git -C "$here" rev-parse --show-toplevel)/modules/agents/skills/forgejo-create-pr/scripts/rebase-push.sh"
if [ "${1:-}" = --all ]; then
  open="$("$here/prs.sh")" || exit 2
  order="$("$here/order.sh" <<<"$open")" || exit 2
  read -r -a prs <<<"$order"
  [ ${#prs[@]} -gt 0 ] || {
    echo "no open PRs"
    exit 0
  }
  echo "order: ${prs[*]}"
  set -- "${prs[@]}"
fi
[ $# -gt 0 ] || {
  echo "usage: triage.sh --all | <pr-number>... (in merge order)" >&2
  exit 2
}
log="$(mktemp -t triage-prs.XXXXXX)" || exit 2
echo "log: $log"

for n in "$@"; do
  row="$("$here/prs.sh" 2>>"$log" | awk -F'\t' -v n="$n" '$1 == n')"
  [ -n "$row" ] || {
    echo "#$n not open"
    continue
  }
  IFS=$'\t' read -r _ branch head on_main _ pane status <<<"$row"
  case "$status" in
  working | blocked)
    [ "$pane" = "${HERDR_PANE_ID-}" ] || {
      echo "#$n skip: agent $pane is $status"
      continue
    }
    ;;
  esac
  sha="$(git -C "$here" rev-parse "$head")"
  if [ "$on_main" = no ]; then
    wt="$(git -C "$here" worktree list --porcelain | awk -v b="branch refs/heads/$branch" '/^worktree /{w = substr($0, 10)} $0 == b {print w}')"
    [ -n "$wt" ] || {
      echo "#$n skip: no local worktree for $branch"
      continue
    }
    sha="$("$rebase_push" "$wt" origin main true 2>>"$log")" || {
      echo "#$n rebase failed, delegate to $pane: $sha"
      continue
    }
  fi
  "$here/ci-state.sh" "$sha" --wait 1800 >/dev/null 2>>"$log"
  case $? in
  0) ;;
  1)
    echo "#$n CI failed on $sha, delegate to $pane"
    continue
    ;;
  3)
    echo "#$n CI still pending on $sha after 30 min"
    continue
    ;;
  *)
    echo "#$n ci-state.sh errored on $sha; see the log"
    continue
    ;;
  esac
  if "$here/merge.sh" "$n" >>"$log" 2>&1; then
    echo "#$n merged $sha"
  else
    echo "#$n $(tail -1 "$log")"
  fi
done
