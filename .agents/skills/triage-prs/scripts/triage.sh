#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
if [ -z "${TRIAGE_PRS_LOCKED-}" ]; then
  wait_for_lock=no
  [ "${1:-}" = --wait ] && wait_for_lock=yes && shift
  lock="$(git -C "$here" rev-parse --path-format=absolute --git-common-dir)/triage-prs.lock" || exit 2
  exec python3 -c '
import datetime, fcntl, json, os, sys
lock, wait_for_lock, script, *args = sys.argv[1:]
fd = os.open(lock, os.O_RDWR | os.O_CREAT, 0o644)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    holder = open(lock).read().strip()
    if wait_for_lock != "yes":
        sys.exit(f"another triage.sh holds {lock}: {holder}\nretry later, or pass --wait")
    print(f"waiting for {lock}: {holder}", file=sys.stderr, flush=True)
    fcntl.flock(fd, fcntl.LOCK_EX)
os.ftruncate(fd, 0)
os.write(fd, (json.dumps({
    "pid": os.getpid(),
    "herdr_workspace_id": os.environ.get("HERDR_WORKSPACE_ID"),
    "started": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
    "args": args,
}) + "\n").encode())
os.set_inheritable(fd, True)
os.environ["TRIAGE_PRS_LOCKED"] = "1"
os.execv(script, [script, *args])
' "$lock" "$wait_for_lock" "$0" "$@"
fi
unset TRIAGE_PRS_LOCKED
approved=no
[ "${1:-}" = --approved ] && approved=yes && shift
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
  echo "usage: triage.sh [--wait] [--approved] --all | <pr-number>... (in merge order)" >&2
  exit 2
}
log="$(mktemp -t triage-prs.XXXXXX)" || exit 2
echo "log: $log"

delegate() {
  local n="$1" branch="$2" pane="$3" wt="$4" line="$5" problem="$6"
  if [ "$pane" = "${HERDR_PANE_ID-}" ]; then
    echo "$line, fix it in this pane"
    return
  fi
  [ -n "$wt" ] || {
    echo "$line, not delegated: no local worktree for $branch"
    return
  }
  if [ "$pane" = none ]; then
    pane="$(herdr tab create --cwd "$wt" --label "$branch" --no-focus 2>>"$log" | jq -er .result.root_pane.pane_id)" &&
      herdr agent start "$branch" --kind claude --pane "$pane" >>"$log" 2>&1 || {
      echo "$line, not delegated: starting an agent in $wt failed; see the log"
      return
    }
  fi
  herdr agent prompt "$pane" "PR #$n ($branch) needs a fix before it can merge. origin/main is now $(git -C "$here" rev-parse origin/main).
$problem
Bar: verify-change passes for the affected profile; every commit is signed (git verify-commit); push with git push --force-with-lease.
Do not merge the PR. Reply with one line: the new head SHA." --wait --until working --until blocked --timeout 60000 >>"$log" 2>&1 || {
    echo "$line, prompting $pane failed; see the log"
    return
  }
  echo "$line, prompted $pane"
}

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
  wt="$(git -C "$here" worktree list --porcelain | awk -v b="branch refs/heads/$branch" '/^worktree /{w = substr($0, 10)} $0 == b {print w}')"
  if [ "$on_main" = no ]; then
    [ -n "$wt" ] || {
      echo "#$n skip: no local worktree for $branch"
      continue
    }
    sha="$("$rebase_push" "$wt" origin main true 2>>"$log")" || {
      delegate "$n" "$branch" "$pane" "$wt" "#$n rebase failed: $sha" \
        "Rebase conflict: $sha. Rebase onto origin/main and resolve it, keeping the intent of both sides."
      continue
    }
  fi
  "$here/ci-state.sh" "$sha" --wait 1800 >/dev/null 2>>"$log"
  case $? in
  0) ;;
  1)
    delegate "$n" "$branch" "$pane" "$wt" "#$n CI failed on $sha" \
      "CI failed on $sha. Find the cause with the investigate-forgejo-ci skill and fix it."
    continue
    ;;
  4)
    echo "#$n CI cancelled (no run failed) on $sha: push a new commit to rerun it, or wait"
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
  if [ "$approved" = no ]; then
    verdict="$(git -C "$here" show "origin/main:$(git -C "$here" rev-parse --show-prefix)review-gate.sh" 2>>"$log" |
      (cd "$here" && bash -s origin/main "$sha") 2>>"$log")"
    [ "$verdict" = auto ] || {
      echo "#$n needs a human: review gate on $sha says ${verdict:-nothing}; merge with --approved only once the user approves"
      continue
    }
  fi
  if "$here/merge.sh" "$n" >>"$log" 2>&1; then
    echo "#$n merged $sha"
    if [ -n "$wt" ] && command -v herdr-attachments >/dev/null; then
      herdr-attachments sync --force --cwd "$wt" >>"$log" 2>&1 || echo "#$n herdr-attachments sync failed; see the log"
    fi
  else
    echo "#$n $(tail -1 "$log")"
  fi
done
