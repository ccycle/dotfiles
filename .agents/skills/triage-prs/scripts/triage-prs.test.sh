#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
expected='["Markdown links / References (push)","Verify / Syntax + Structure + Build (push)"]'
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok   $1"
  else
    echo "FAIL $1: expected [$3], got [$2]"
    failures=$((failures + 1))
  fi
}

classify() {
  local statuses="" s
  for s in "$@"; do
    statuses="$statuses${statuses:+,}{\"status\":\"${s%%=*}\",\"context\":\"${s#*=}\"}"
  done
  jq -r --argjson expected "$expected" -f "$here/ci-state.jq" <<<"{\"statuses\":[$statuses]}"
}

check "green when every expected context passed and path-filtered Lint did not run" \
  "$(classify "success=Markdown links / References (push)" "success=Verify / Syntax + Structure + Build (push)")" success
check "red as soon as one context fails while Build is still pending" \
  "$(classify "failure=Lint / Formatter (push)" "success=Markdown links / References (push)" "pending=Verify / Syntax + Structure + Build (push)")" failure
check "pending while an expected context has not been reported" \
  "$(classify "success=Markdown links / References (push)")" pending
check "pending right after a push, when Forgejo reports statuses as null" \
  "$(jq -r --argjson expected "$expected" -f "$here/ci-state.jq" <<<'{"statuses":null}' 2>&1)" pending
check "pending while a path-filtered workflow that did run is unfinished" \
  "$(classify "pending=Lint / Formatter (push)" "success=Markdown links / References (push)" "success=Verify / Syntax + Structure + Build (push)")" pending

"$here/ci-state.sh" >/dev/null 2>&1
check "ci-state.sh rejects a missing sha" "$?" 2
"$here/ci-state.sh" HEAD --wait soon >/dev/null 2>&1
check "ci-state.sh rejects a non-numeric timeout" "$?" 2
"$here/merge.sh" >/dev/null 2>&1
check "merge.sh rejects a missing PR number" "$?" 1

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
git init -q --bare -b main "$tmp/remote.git"
git clone -q "$tmp/remote.git" "$tmp/main" 2>/dev/null
git -C "$tmp/main" config user.name test
git -C "$tmp/main" config user.email test@invalid
git -C "$tmp/main" config commit.gpgsign false
commit() { # commit <repo> <file> <content>
  echo "$3" >"$1/$2" && git -C "$1" add "$2" && git -C "$1" commit -qm "$2"
}
commit "$tmp/main" shared base
git -C "$tmp/main" push -q origin main
for b in clean conflicting; do
  git -C "$tmp/main" worktree add -q -b "$b" "$tmp/$b" main
done
commit "$tmp/clean" own clean
commit "$tmp/conflicting" shared conflicting
git -C "$tmp/main" push -q origin clean conflicting
git -C "$tmp/main" worktree add -q -b overlap "$tmp/overlap" origin/main
commit "$tmp/overlap" shared overlap
rows="$(printf 'pr\tbranch\thead\n30\tconflicting\tconflicting\n10\toverlap\toverlap\n20\tclean\tclean\n')"
check "order.sh puts PRs that share no files first, then overlapping ones by number" \
  "$(cd "$tmp/main" && "$here/order.sh" <<<"$rows")" "20 10 30"

real_git="$(command -v git)"
mkdir -p "$tmp/stub" "$tmp/skills/triage-prs/scripts" "$tmp/skills/investigate-forgejo-ci/scripts"
cp "$here/merge.sh" "$tmp/skills/triage-prs/scripts/merge.sh"
printf '#!/usr/bin/env bash\nexit 0\n' >"$tmp/skills/triage-prs/scripts/ci-state.sh"
cat >"$tmp/skills/investigate-forgejo-ci/scripts/fj-curl.sh" <<'STUB'
#!/usr/bin/env bash
touch "$MERGED_MARK"
[ "$LAND" = 1 ] && "$REAL_GIT" -C "$REMOTE" update-ref refs/heads/main "$HEAD_SHA"
echo 200
STUB
cat >"$tmp/stub/curl" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$CURL_LOG"
merged=false
[ -e "$MERGED_MARK" ] && merged=true
echo "{\"merged\":$merged,\"state\":\"open\",\"base\":{\"ref\":\"${BASE_REF:-main}\"},\"head\":{\"sha\":\"$HEAD_SHA\"}}"
STUB
cat >"$tmp/stub/git" <<'STUB'
#!/usr/bin/env bash
[ "$1" = verify-commit ] && exit 0
if [ "$1" = fetch ] && [[ " $* " == *" main "* ]]; then
  echo fetch >>"$FETCH_LOG"
  if [ "$(wc -l <"$FETCH_LOG")" -le "$FETCH_FAILS" ]; then
    echo "error: cannot lock ref 'refs/remotes/origin/main'" >&2
    exit 1
  fi
fi
exec "$REAL_GIT" "$@"
STUB
chmod +x "$tmp"/stub/* "$tmp"/skills/*/scripts/*.sh
git -C "$tmp/main" worktree add -q -b pr "$tmp/pr" origin/main
commit "$tmp/pr" pr-file pr
git -C "$tmp/pr" push -q origin pr
git clone -q "$tmp/remote.git" "$tmp/landing" 2>/dev/null
landing_head="$(git -C "$tmp/pr" rev-parse HEAD)"
base_head="$(git -C "$tmp/remote.git" rev-parse refs/heads/main)"
run_merge() {
  rm -f "$tmp/merged.mark"
  : >"$tmp/fetch.log"
  git -C "$tmp/remote.git" update-ref refs/heads/main "$base_head"
  (cd "$tmp/landing" && PATH="$tmp/stub:$PATH" REAL_GIT="$real_git" REMOTE="$tmp/remote.git" HEAD_SHA="$landing_head" \
    MERGED_MARK="$tmp/merged.mark" CURL_LOG="$tmp/curl.log" FETCH_LOG="$tmp/fetch.log" LAND="$1" FETCH_FAILS="$2" "$tmp/skills/triage-prs/scripts/merge.sh" 7 2>&1)
}
fetch_calls() { wc -l <"$tmp/fetch.log" | tr -d ' '; }

touch "$tmp/already-merged.mark"
check "merge.sh refuses an already merged PR before reading the token" \
  "$(PATH="$tmp/stub:$PATH" MERGED_MARK="$tmp/already-merged.mark" CURL_LOG="$tmp/curl.log" HEAD_SHA="$landing_head" \
    "$tmp/skills/triage-prs/scripts/merge.sh" 104 2>&1)" "refusing to merge #104: already merged"
check "merge.sh asked the curl stub, not Forgejo, for PR #104" \
  "$(cat "$tmp/curl.log")" "-fsS https://forgejo.mac-mini-m4-pro.internal/api/v1/repos/ccycle/dotfiles/pulls/104"

: >"$tmp/curl.log"
out="$(BASE_REF=agent-cost-routing-p2 run_merge 1 0)"
code=$?
check "merge.sh refuses a PR whose base is not main" "$code" 1
check "merge.sh names the base and the retarget fix" \
  "$([[ $out == *"base is agent-cost-routing-p2, not main; retarget it"* ]] && echo yes)" yes
check "merge.sh never POSTed /merge for a non-main base" "$(grep -c -- '-X POST' "$tmp/curl.log" || true)" 0

out="$(run_merge 0 0)"
code=$?
check "merge.sh fails when Forgejo reports merged but main never moved" "$code" 1
check "merge.sh says the PR is merged but not on main and must be re-landed" \
  "$([[ $out == *"marks the PR merged but head $landing_head is not on origin/main; it has to be re-landed"* ]] && echo yes)" yes
out="$(run_merge 1 0)"
code=$?
check "merge.sh succeeds when the head reached main" "$code" 0
out="$(run_merge 1 1)"
code=$?
check "merge.sh retries the post-merge fetch once on a ref-lock race" "$code" 0
check "merge.sh fetched main twice after one failure" "$(fetch_calls)" 2
out="$(run_merge 1 2)"
code=$?
check "merge.sh fails when the post-merge fetch fails twice" "$code" 1
check "merge.sh gives up after two post-merge fetches" "$(fetch_calls)" 2

repo="$tmp/ci"
git init -q -b main "$repo"
git -C "$repo" config user.name test
git -C "$repo" config user.email test@invalid
git -C "$repo" config commit.gpgsign false
git -C "$repo" remote add origin https://forgejo.test/o/r.git
commit "$repo" f x
ci_sha="$(git -C "$repo" rev-parse HEAD)"
cat >"$tmp/stub/curl" <<'STUB'
#!/usr/bin/env bash
case "$*" in
*/commits/*/status) echo '{"statuses":[{"status":"failure","context":"c"}]}' ;;
*/actions/runs\?*) jq -n --arg sha "$HEAD_SHA" --arg st "$RUN_STATUS" '{workflow_runs:[{status:$st,workflow_id:"w",html_url:"u",created:"t",id:1,commit_sha:$sha}]}' ;;
*/jobs) echo '[]' ;;
esac
STUB
chmod +x "$tmp/stub/curl"
ci_state() { (
  cd "$repo" && PATH="$tmp/stub:$PATH" REAL_GIT="$real_git" FETCH_LOG=/dev/null FETCH_FAILS=0 HEAD_SHA="$ci_sha" RUN_STATUS="$1" "$here/ci-state.sh" "$ci_sha" >/dev/null 2>&1
  echo $?
); }
check "ci-state.sh exits 4 for a failed commit status whose only run was cancelled" "$(ci_state cancelled)" 4
check "ci-state.sh exits 1 for a failed run" "$(ci_state failure)" 1

self="$tmp/main/self"
mkdir -p "$self"
cp "$here/triage.sh" "$self/triage.sh"
printf '#!/usr/bin/env bash\nprintf "5\\tb\\tHEAD\\tyes\\tsuccess\\twX:p1\\tworking\\n"\n' >"$self/prs.sh"
printf '#!/usr/bin/env bash\nexit 0\n' >"$self/ci-state.sh"
printf '#!/usr/bin/env bash\necho merged >>"%s/merge.log"\n' "$tmp" >"$self/merge.sh"
chmod +x "$self"/*.sh
printf '#!/usr/bin/env bash\nexit 4\n' >"$self/ci-state.sh"
check "triage.sh reports a cancelled run instead of delegating it" \
  "$(HERDR_PANE_ID=wX:p1 "$self/triage.sh" 5 | grep -c '^#5 CI cancelled (no run failed)')" 1
printf '#!/usr/bin/env bash\nexit 1\n' >"$self/ci-state.sh"
check "triage.sh leaves a failed run to the PR's own agent when that agent runs it" \
  "$(HERDR_PANE_ID=wX:p1 "$self/triage.sh" 5 | grep -c '^#5 CI failed on .*, fix it in this pane$')" 1
cat >"$tmp/stub/herdr" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$HERDR_LOG"
case "$1 $2" in
"tab create") echo '{"result":{"root_pane":{"pane_id":"wN:p9"}}}' ;;
esac
STUB
chmod +x "$tmp/stub/herdr"
export HERDR_LOG="$tmp/herdr.log"
triage_other_pane() {
  : >"$HERDR_LOG"
  printf '#!/usr/bin/env bash\nprintf "5\\tclean\\tHEAD\\tyes\\tfailure\\t%s\\t%s\\n"\n' "$1" "$2" >"$self/prs.sh"
  HERDR_PANE_ID=wY:p1 PATH="$tmp/stub:$PATH" REAL_GIT="$real_git" "$self/triage.sh" 5 | grep -v '^log:'
}
out="$(triage_other_pane wX:p2 idle)"
check "triage.sh prompts the PR's agent on a failed run" "$out" "#5 CI failed on $(git -C "$tmp/main" rev-parse HEAD), prompted wX:p2"
check "the prompt goes to the PR's pane and names the PR and the failure" \
  "$(grep -c '^agent prompt wX:p2 PR #5 (clean) needs a fix' "$HERDR_LOG") $(grep -c '^CI failed on .* investigate-forgejo-ci' "$HERDR_LOG")" "1 1"
out="$(triage_other_pane none none)"
check "triage.sh starts an agent in the PR's worktree when it has none" \
  "$(grep -c "^tab create --cwd .*/clean --label clean --no-focus$" "$HERDR_LOG") $(grep -c '^agent start clean --kind claude --pane wN:p9' "$HERDR_LOG")" "1 1"
check "triage.sh prompts the agent it started" "${out##*, }" "prompted wN:p9"
printf '#!/usr/bin/env bash\nprintf "5\\tb\\tHEAD\\tyes\\tsuccess\\twX:p1\\tworking\\n"\n' >"$self/prs.sh"
printf '#!/usr/bin/env bash\nexit 0\n' >"$self/ci-state.sh"
check "triage.sh merges a busy agent's PR when that agent itself runs it" \
  "$(HERDR_PANE_ID=wX:p1 "$self/triage.sh" 5 | grep -c '^#5 merged')" 1
check "triage.sh skips a busy agent's PR when another pane runs it" \
  "$(HERDR_PANE_ID=wY:p1 "$self/triage.sh" 5 | grep -v '^log:')" "#5 skip: agent wX:p1 is working"
check "triage.sh called merge.sh only for the PR's own agent" "$(wc -l <"$tmp/merge.log" | tr -d ' ')" 1
printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >>"%s/contents.log"\n' "$tmp" >"$tmp/stub/herdr-attachments"
chmod +x "$tmp/stub/herdr-attachments"
printf '#!/usr/bin/env bash\nprintf "5\\tclean\\tHEAD\\tyes\\tsuccess\\tnone\\tidle\\n"\n' >"$self/prs.sh"
PATH="$tmp/stub:$PATH" REAL_GIT="$real_git" "$self/triage.sh" 5 >/dev/null
check "triage.sh refreshes the merged PR's sidebar state in its worktree" "$(grep -c '^sync --force --cwd .*/clean$' "$tmp/contents.log")" 1

own_scripts_rebase() { # own_scripts_rebase <name> <pr-number>...
  local repo="$tmp/$1" wt="$tmp/$1-wt" rp=modules/agents/skills/forgejo-create-pr/scripts
  shift
  git init -q --bare -b main "$repo.git"
  git clone -q "$repo.git" "$repo" 2>/dev/null
  git -C "$repo" config user.name test
  git -C "$repo" config user.email test@invalid
  git -C "$repo" config commit.gpgsign false
  mkdir -p "$repo/s" "$repo/$rp"
  cp "$here/triage.sh" "$repo/s/triage.sh"
  cp "$here/../../../../$rp/rebase-push.sh" "$repo/$rp/rebase-push.sh"
  cat >"$repo/s/prs.sh" <<'STUB'
#!/usr/bin/env bash
on_main=no
git -C "$(dirname "$0")" merge-base --is-ancestor origin/main pr && on_main=yes
printf '%s\tpr\tpr\t%s\tsuccess\twX:p1\tidle\n' 5 "$on_main" 6 "$on_main"
STUB
  printf '#!/usr/bin/env bash\nexit 0\n' >"$repo/s/ci-state.sh"
  printf '#!/usr/bin/env bash\nexit 0\n' >"$repo/s/merge.sh"
  chmod +x "$repo"/s/*.sh "$repo/$rp/rebase-push.sh"
  git -C "$repo" add . && git -C "$repo" commit -qm scripts && git -C "$repo" push -q origin main
  git -C "$repo" worktree add -q -b pr "$wt" main
  commit "$wt" own pr
  git -C "$wt" push -q origin pr
  perl -pi -e 's/^unset TRIAGE_PRS_LOCKED$/$&\necho new-version/' "$repo/s/triage.sh"
  cat >"$repo/s/ci-state.sh" <<'STUB'
#!/usr/bin/env bash
python3 -c 'import fcntl, sys; fcntl.flock(open(sys.argv[1]), fcntl.LOCK_EX | fcntl.LOCK_NB)' \
  "$(git -C "$(dirname "$0")" rev-parse --path-format=absolute --git-common-dir)/triage-prs.lock" 2>/dev/null || echo held >>"$LOCK_SEEN"
STUB
  git -C "$repo" commit -qam new-scripts && git -C "$repo" push -q origin main
  [ -z "${REJECT_PUSH-}" ] || {
    printf '#!/bin/sh\nexit 1\n' >"$repo.git/hooks/pre-receive"
    chmod +x "$repo.git/hooks/pre-receive"
  }
  : >"$tmp/lock.seen"
  HERDR_PANE_ID=wX:p1 PATH="$tmp/stub:$PATH" REAL_GIT="$real_git" FETCH_LOG=/dev/null FETCH_FAILS=0 LOCK_SEEN="$tmp/lock.seen" \
    "$wt/s/triage.sh" "$@" 2>/dev/null | grep -v '^log:' | sed 's/ [0-9a-f]\{40\}$//; s/rebase failed: .*, fix/rebase failed, fix/'
}
check "triage.sh restarts with the new scripts after rebasing its own worktree" \
  "$(own_scripts_rebase self-rebase 5)" "$(printf 'new-version\n#5 merged')"
check "the restarted triage.sh still holds the lock" "$(cat "$tmp/lock.seen")" held
check "triage.sh restarts for the remaining PRs when its own rebase was not pushed" \
  "$(REJECT_PUSH=1 own_scripts_rebase self-rebase-rejected 5 6 | head -2)" "$(printf '#5 rebase failed, fix it in this pane\nnew-version')"

cat >"$self/prs.sh" <<'STUB'
#!/usr/bin/env bash
echo "$RUN $(cat "$MAIN_STATE")" >>"$PRS_CALLS"
[ -p "$GATE" ] && read -r _ <"$GATE" && rm -f "$GATE"
printf '5\tb\tHEAD\tyes\tsuccess\twX:p1\tidle\n'
STUB
printf '#!/usr/bin/env bash\ncut -f1\n' >"$self/order.sh"
cat >"$self/merge.sh" <<'STUB'
#!/usr/bin/env bash
echo "merged by $RUN" >"$MAIN_STATE"
STUB
chmod +x "$self"/*.sh
export MAIN_STATE="$tmp/main-state" PRS_CALLS="$tmp/prs-calls" GATE="$tmp/gate"
echo initial >"$MAIN_STATE"
: >"$PRS_CALLS"
mkfifo "$GATE"
calls() { wc -l <"$PRS_CALLS" | tr -d ' '; }
stop() {
  pkill -9 -P "$1"
  kill -9 "$1"
  wait "$1" 2>/dev/null
}
finish() {
  for _ in $(seq 100); do
    kill -0 "$2" 2>/dev/null || {
      wait "$2"
      return
    }
    sleep 0.1
  done
  stop "$2"
  check "the $1 run finishes within 10 s" running finished
  return 124
}
wait_for_prs_calls() {
  for _ in $(seq 100); do
    [ "$(calls)" -ge "$1" ] && return 0
    sleep 0.1
  done
  stop "$2"
  check "the $3 run reaches prs.sh within 10 s" "$(calls) calls" "$1 calls"
  exit "$failures"
}

RUN=holder HERDR_WORKSPACE_ID=wHolder "$self/triage.sh" --all >/dev/null 2>&1 &
holder=$!
wait_for_prs_calls 1 "$holder" holder
GATE='' RUN=contender "$self/triage.sh" --all >"$tmp/contender.out" 2>&1 &
finish contender $!
check "triage.sh fails fast while another run holds the lock" "$?" 1
out="$(cat "$tmp/contender.out")"
check "triage.sh names the holder's pid and herdr workspace" \
  "$([[ $out == *"\"pid\": $holder,"* && $out == *'"herdr_workspace_id": "wHolder"'* ]] && echo yes)" yes
check "triage.sh takes the lock before snapshotting PRs" "$(calls)" 1

GATE='' RUN=waiter "$self/triage.sh" --wait --all >/dev/null 2>&1 &
waiter=$!
sleep 1
check "triage.sh --wait does not start while the lock is held" "$(calls)" 1
echo >"$GATE"
finish holder "$holder"
finish waiter "$waiter"
check "triage.sh --wait snapshots PRs only after the holder's merge landed" \
  "$(grep -m1 '^waiter ' "$PRS_CALLS")" "waiter merged by holder"

: >"$PRS_CALLS"
mkfifo "$GATE"
RUN=killed "$self/triage.sh" --all >/dev/null 2>&1 &
killed=$!
wait_for_prs_calls 1 "$killed" killed
stop "$killed"
rm "$GATE"
RUN=after-kill "$self/triage.sh" --all >/dev/null 2>&1 &
finish after-kill $!
check "triage.sh gets the lock after the holder was killed with kill -9" "$?" 0

exit "$failures"
