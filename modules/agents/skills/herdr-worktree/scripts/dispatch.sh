#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: dispatch.sh --name <branch> --prompt-file <path> --base <ref> --kind <kind> [--model <id>] [--priority p0..p3] [--issue <id>] [--summary <text>] [--allow-overlap]
       dispatch.sh --name <branch> --prompt-file <path> --base <ref> --weight light|heavy [--priority p0..p3] [--issue <id>] [--summary <text>] [--allow-overlap]
       dispatch.sh --into <branch> --prompt-file <path>

Create a herdr worktree on a new branch <branch> cut from <ref>, start a
<kind> agent in it (see `herdr agent start --help` for kinds), and send it the
prompt in <path>. Waits only until the agent starts working on the prompt,
resending it up to three times, and fails naming the agent and pane if it never
does; it does not wait for the task to finish.

The prompt ends with two notes: this checkout's HEAD (the commit the prompt's
evidence was read at, asking the agent to check the cited paths for later
commits before implementing), and the default end-of-task instruction to push
the branch and open its one PR unless the task says otherwise. With a new worktree
the named commit is the merge-base of HEAD and --base, which --base contains;
when HEAD has commits --base lacks, the prompt also says to re-check evidence
from them.

  --into <branch>  Send the prompt to the agent already running in the existing
                   worktree of <branch> instead of creating a worktree. Fails if
                   the branch has no worktree, is already merged into
                   origin's default branch, or has no agent or an agent that is
                   working or blocked.
  --model <id>     Forwarded to the agent CLI as `--model <id>`.
                   Omit it to use the agent CLI's own default.
  --weight <w>     Instead of --kind and --model, let route.sh pick both from
                   the remaining agent quota in the local Prometheus; prints
                   each candidate's quota to stderr.
  --priority <p>   daglite issue priority (p0..p3); daglite's default when omitted.
  --issue <id>     Link the worktree to this existing daglite issue instead of
                   registering a new one, e.g. a follow-up issue created with
                   `daglite issue add --blocked-by` that has just become ready.
                   The prompt then needs no "Done when:" list: the issue has
                   its checks already.
  --summary <text> Optional one-line summary recorded in herdr-attachments.
  --allow-overlap  Create the worktree even when the prompt names a file another
                   open, unmerged worktree's branch changes since --base. Without it,
                   that overlap refuses the dispatch and names the branches.

When daglite is installed, a new worktree is also registered as an issue,
so the prompt needs a line `Done when:` followed by a list; without one the
dispatch is refused before anything is created. The same holds for a first
"# " heading longer than daglite allows for an issue title, or a first
paragraph after it longer than it allows for a description. The issue is
assigned to the started agent, and the prompt tells the agent its issue id and
to split its work into sub-issues.
EOF
}

die() {
  printf 'dispatch: %s\n' "$*" >&2
  exit 1
}

name='' issue_id='' prompt_file='' base='' kind='' model='' into='' summary='' weight='' allow_overlap='' priority=''
while [ $# -gt 0 ]; do
  case "$1" in
  --name) name=${2:?--name needs a value} ;;
  --prompt-file) prompt_file=${2:?--prompt-file needs a value} ;;
  --base) base=${2:?--base needs a value} ;;
  --kind) kind=${2:?--kind needs a value} ;;
  --model) model=${2:?--model needs a value} ;;
  --into) into=${2:?--into needs a value} ;;
  --summary) summary=${2:?--summary needs a value} ;;
  --weight) weight=${2:?--weight needs a value} ;;
  --priority) priority=${2:?--priority needs a value} ;;
  --issue) issue_id=${2:?--issue needs a value} ;;
  --allow-overlap)
    allow_overlap=1
    shift
    continue
    ;;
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

[ -n "$prompt_file" ] || die "--prompt-file is required"
[ -s "$prompt_file" ] || die "prompt file is missing or empty: $prompt_file"
[ "${HERDR_ENV:-}" = 1 ] || die "not running inside Herdr (HERDR_ENV is not 1)"

head_commit=$(git rev-parse --short HEAD) ||
  die "run from the git checkout the prompt's evidence was read in"

build_prompt() {
  local evidence_commit=$1
  printf '%s\n\nEvidence in this prompt was read at commit %s. Before implementing, run `git merge-base --is-ancestor %s HEAD`; if it fails, HEAD lacks that evidence: rebase onto a ref that contains %s first. Then run `git log --oneline %s..HEAD -- <paths this prompt cites>`; if it lists commits, re-check the finding against HEAD first.' \
    "$(cat "$prompt_file")" "$evidence_commit" "$evidence_commit" "$evidence_commit" "$evidence_commit"
  if [ "$evidence_commit" != "$head_commit" ]; then
    printf '\n\nThe checkout this prompt was written in is at %s, which --base lacks; that commit is not the evidence commit above. Any finding in this prompt that came from commits the base lacks must be re-checked against HEAD before you rely on it.' "$head_commit"
  fi
  printf '\n\nUnless the task above says otherwise, when your work is finished, push the branch and, only if the branch has no PR in any state (open, merged, or closed), open one (if it has one and it is not open, stop and report instead of pushing more work to it) for the forge that `git remote get-url origin` points at, per ~/.claude/rules/loop-engineering.md: use the forgejo-create-pr skill for Forgejo (it starts the reflect skill itself), or `gh pr create` for GitHub followed by `/reflect`.'
}

received_by() {
  local agent
  agent=$(herdr agent get "$1" | jq -c ".result.agent") || return 1
  case $(jq -r ".agent_status" <<<"$agent") in working | blocked) return 0 ;; esac
  [ "$(jq -r ".agent_session.kind // empty" <<<"$agent")" = path ] && [ -s "$(jq -r ".agent_session.value" <<<"$agent")" ]
}

deliver() {
  local target=$1 text=$2 attempt
  for attempt in 1 2 3; do
    herdr agent prompt "$target" "$text" --wait --until working --until blocked --until "done" --timeout 20000 >/dev/null && return 0
    received_by "$target" && return 0
    printf "dispatch: agent %s did not start on the prompt (attempt %s/3)\n" "$target" "$attempt" >&2
    sleep 3
  done
  return 1
}

done_when_items() {
  awk '
    function emit() { if (item != "") print item; item = "" }
    /^Done when:[[:space:]]*$/ { inside = 1; next }
    !inside { next }
    /^([-*]|[0-9]+\.)[[:space:]]+/ { emit(); sub(/^([-*]|[0-9]+\.)[[:space:]]+/, ""); item = $0; next }
    item != "" && /^[[:space:]]+[^[:space:]]/ { sub(/^[[:space:]]+/, ""); item = item " " $0; next }
    item == "" && /^[[:space:]]*$/ { next }
    { emit(); inside = 0 }
    END { emit() }
  ' "$prompt_file"
}

default_branch=''
fetch_default_branch() {
  default_branch=$(git symbolic-ref --short refs/remotes/origin/HEAD | sed 's|^origin/||') ||
    die "cannot resolve origin's default branch; run: git remote set-head origin --auto"
  git fetch -q origin || die "git fetch origin failed; merged branches cannot be detected"
}

branch_merged() {
  local b=$1 cherry
  if git merge-base --is-ancestor "$b" "origin/$default_branch" 2>/dev/null; then
    [ "$(git reflog show --format=%H "refs/heads/$b" -- 2>/dev/null | wc -l)" -gt 1 ]
    return
  fi
  cherry=$(git cherry "origin/$default_branch" "$b" 2>/dev/null) && [ -n "$cherry" ] && ! grep -qv '^-' <<<"$cherry"
}

worktrees() {
  local list agents
  list=$(herdr worktree list) && agents=$(herdr agent list) || return 1
  jq --argjson a "$agents" '.result.worktrees[] |= (.path as $p | .branch //= ([$a.result.agents[] | select(.cwd == $p) | .name // empty] | first))' <<<"$list"
}

if [ -n "$into" ]; then
  for v in name base kind model summary weight allow_overlap priority; do
    [ -z "${!v}" ] || die "--into cannot be combined with --${v}"
  done
  path=$(worktrees | jq -er --arg b "$into" '[.result.worktrees[] | select(.branch == $b) | .path] | first // empty') ||
    die "no worktree for branch: $into"
  fetch_default_branch
  ! branch_merged "$into" ||
    die "$into is already merged into origin/$default_branch; dispatch a new worktree with --name <new-branch> --base $default_branch instead"
  agent=$(herdr agent list | jq -c --arg p "$path" '[.result.agents[] | select(.cwd == $p)] | first // empty')
  [ -n "$agent" ] || die "worktree $path has no agent; start one with herdr agent start"
  status=$(jq -r '.agent_status' <<<"$agent")
  case "$status" in
  working | blocked) die "agent in $into is $status; try again when it is idle" ;;
  esac
  target=$(jq -r '.pane_id' <<<"$agent")
  deliver "$target" "$(build_prompt "$head_commit")" ||
    die "agent $target in $into did not receive the prompt; inspect it with: herdr agent read $target"
  printf 'Sent prompt to existing agent %s (%s, was %s)\n' "$target" "$into" "$status"
  exit 0
fi

if [ -n "$weight" ]; then
  [ -z "$kind$model" ] || die "--weight picks --kind and --model itself; pass either --weight or --kind/--model"
  route=$("$(dirname "${BASH_SOURCE[0]}")/route.sh" --weight "$weight" --prometheus http://127.0.0.1:9090) && route_status=0 || route_status=$?
  [ -n "$route" ] || die "route.sh could not read agent quota from Prometheus; pass --kind (and --model) instead"
  jq -r '.candidates[] | "dispatch: \(.kind) \(.quota // "") \(if .ok then (if .pressured then "pressured" else "ok" end) else "skipped" end): \(.why)"' <<<"$route" >&2
  [ "$route_status" -eq 0 ] || die "every agent is rate limited or unavailable (see the candidates above); wait for a reset or pass --kind (and --model)"
  kind=$(jq -r '.kind' <<<"$route")
  model=$(jq -r '.model // empty' <<<"$route")
  printf 'dispatch: --weight %s chose kind %s, model %s\n' "$weight" "$kind" "${model:-default}" >&2
fi

for v in name base kind; do
  [ -n "${!v}" ] || die "--${v//_/-} is required"
done
[[ $name =~ ^[a-z][a-z0-9_-]{0,31}$ ]] ||
  die "--name must start with a lowercase letter and contain only lowercase letters, digits, '-' or '_' (1-32 characters; got ${#name}): $name"

fetch_default_branch
overlaps=''
while IFS= read -r b; do
  ! branch_merged "$b" || continue
  paths=$(git diff --name-only "$base...$b" 2>/dev/null | grep -oFf - "$prompt_file" | sort -u | paste -sd ' ' -) || continue
  overlaps+="  $b: $paths"$'\n'
done < <(worktrees | jq -r '.result.worktrees[].branch // empty')
if [ -n "$overlaps" ] && [ -z "$allow_overlap" ]; then
  printf 'dispatch: the prompt names files that open worktrees already change:\n%s' "$overlaps" >&2
  die "send it to that worktree with --into <branch>, or rerun with --allow-overlap if the work is unrelated"
fi

first_paragraph() {
  awk '!heading && /^# / { heading = 1; next } heading && NF { text = text (text == "" ? "" : " ") $0; next } heading && text != "" { exit } END { print text }' "$prompt_file"
}

issue_args=()
if [ -n "$issue_id" ]; then
  command -v daglite >/dev/null 2>&1 || die "--issue needs daglite, which is not installed"
elif command -v daglite >/dev/null 2>&1; then
  while IFS= read -r item; do
    issue_args+=(--check "$item")
  done < <(done_when_items)
  [ ${#issue_args[@]} -gt 0 ] ||
    die "the prompt has no \"Done when:\" list; add a line \"Done when:\" followed by one \"- \" item per completion criterion, so daglite can register the issue"
  title=$(sed -n 's/^# //p' "$prompt_file" | head -n 1)
  issue_args+=(--title "${title:-$name}")
  description=$(first_paragraph)
  [ -z "$description" ] || issue_args+=(--description "$description")
  [ -z "$priority" ] || issue_args+=(--priority "$priority")
  daglite issue validate --title "${title:-$name}" ${description:+--description "$description"} ||
    die "daglite refused the issue title (the first \"# \" heading) or description (the paragraph after it), nothing was created; if it does not know \"issue validate\", the installed daglite is older than this script: rebuild"
elif [ -n "$priority" ]; then
  die "--priority needs daglite, which is not installed"
fi

main_checkout=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
evidence_commit=$(git merge-base "$base" HEAD) ||
  die "--base $base shares no history with HEAD; pass the default branch"
evidence_commit=$(git rev-parse --short "$evidence_commit")
prompt=$(build_prompt "$evidence_commit")
created_json=$(herdr worktree create --cwd "$main_checkout" --base "$base" \
  --branch "$name" --no-focus --json)
pane_id=$(jq -er '.result.root_pane.pane_id' <<<"$created_json")
ws_id=$(jq -r '.result.workspace.workspace_id // empty' <<<"$created_json")

issue=''
if [ -n "$issue_id" ] || [ ${#issue_args[@]} -gt 0 ]; then
  [ -n "$ws_id" ] || die "herdr worktree create returned no workspace id; the issue of $name is not registered"
  worktree_path=$(jq -er '.result.worktree.path' <<<"$created_json") ||
    die "herdr worktree create returned no worktree path; the issue of $name is not registered"
  repo_key=$(git -C "$main_checkout" rev-parse --path-format=absolute --git-common-dir)
  link_args=(--worktree-path "$worktree_path" --repository "$repo_key" --branch "$name" --workspace "$ws_id")
  if [ -n "$issue_id" ]; then
    daglite issue edit "$issue_id" ${priority:+--priority "$priority"} "${link_args[@]}" >/dev/null && issue=$issue_id
  else
    issue=$(daglite issue add "${issue_args[@]}" "${link_args[@]}")
  fi &&
    daglite observe worktree --issue "$issue" true >/dev/null ||
    die "daglite could not register the issue of $name; its worktree exists in pane $pane_id but no agent was started"
  prompt+=$(printf '\n\nYour daglite issue is %s. Before you start, split your work into sub-issues, one per step, with `daglite issue add --parent %s --title <step>`; mark each with `daglite issue start <id>` when you begin it and `daglite issue close <id>` when it is finished. If you publish output for the human to review (a report, an artifact URL, a file), record its link with `daglite issue edit %s --artifact <url-or-path>`.' "$issue" "$issue" "$issue")
fi

if command -v herdr-attachments >/dev/null 2>&1 && [ -n "$ws_id" ]; then
  if [ -z "$summary" ]; then
    summary=$(sed -n 's/^# //p' "$prompt_file" | head -n 1 | cut -c1-140)
    [ -n "$summary" ] || summary=$(grep -Ev '^[[:space:]]*($|#|Read ~/.claude/|Bar:|Use the skill:)' "$prompt_file" | head -n 1 | cut -c1-140 || true)
  fi
  if [ -n "$summary" ]; then
    herdr-attachments set-summary --workspace "$ws_id" "$summary" >/dev/null 2>&1 || true
  fi
  dispatched_note="$(date +%F): dispatched --kind $kind${model:+ --model $model}"
  herdr-attachments note --workspace "$ws_id" --append "$dispatched_note" >/dev/null 2>&1 || true
  while IFS= read -r ref_url; do
    [ -n "$ref_url" ] && herdr-attachments add --workspace "$ws_id" --added-by dispatch "$ref_url" >/dev/null 2>&1 || true
  done < <(grep -oE 'https?://[^[:space:]>)\]"'\'']+/(pulls?|issues)/[0-9]+[^[:space:]>)\]"'\'']*' "$prompt_file" | head -n 5 || true)
fi

agent_args=()
[ "$kind" != opencode ] || agent_args+=(--auto)
[ -z "$model" ] || agent_args+=(--model "$model")
started_json=$(herdr agent start "$name" --kind "$kind" --pane "$pane_id" ${agent_args[@]+-- "${agent_args[@]}"})
if [ -n "$issue" ]; then
  harness=$(jq -er '.result.agent.agent' <<<"$started_json") ||
    die "herdr agent start returned no agent kind for $name; its issue $issue has no assignee"
  session=$(jq -r '.result.agent.agent_session.value // empty' <<<"$started_json")
  daglite session attach --issue "$issue" --harness "$harness" ${model:+--model "$model"} ${session:+--session-id "$session"} >/dev/null ||
    die "daglite could not attach session to issue $issue for agent $name"
fi

deliver "$name" "$prompt" ||
  die "agent $name (kind $kind) in pane $pane_id did not receive the prompt; inspect it with: herdr agent read $name"
printf 'Dispatched %s (base %s, kind %s) in pane %s\n' "$name" "$base" "$kind" "$pane_id"
