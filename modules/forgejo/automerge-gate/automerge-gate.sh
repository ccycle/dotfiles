#!/usr/bin/env bash
set -euo pipefail

: "${MODE:?MODE must be dry-run or enforce}"
: "${FORGEJO_URL:?FORGEJO_URL must name the Forgejo base URL}"
: "${REPO:?REPO must be owner/repo}"
: "${BASE_BRANCH:?BASE_BRANCH must name the protected branch}"
: "${REQUIRED_CONTEXTS:?REQUIRED_CONTEXTS must list, one per line, the CI status contexts that must succeed}"
: "${WORKDIR:?WORKDIR must name the private working copy of the gate}"
: "${CLASSIFY_PR:?CLASSIFY_PR must point at the deployed classify-pr.sh}"
: "${ALLOWED_SIGNERS:?ALLOWED_SIGNERS must point at the allowed_signers file comin verifies against}"
: "${TEXTFILE_DIR:?TEXTFILE_DIR must name the node-exporter textfile directory}"

case "$MODE" in
dry-run) ;;
enforce)
  : "${SIGNING_KEY:?SIGNING_KEY must point at the bot SSH private key in enforce mode}"
  : "${TOKEN_FILE:?TOKEN_FILE must point at the bot Forgejo token in enforce mode}"
  : "${BOT_NAME:?BOT_NAME must name the bot committer}"
  : "${BOT_EMAIL:?BOT_EMAIL must name the bot committer email}"
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.extraHeader
  GIT_CONFIG_VALUE_0="Authorization: token $(cat "$TOKEN_FILE")"
  export GIT_CONFIG_VALUE_0
  export GIT_COMMITTER_NAME=$BOT_NAME GIT_COMMITTER_EMAIL=$BOT_EMAIL
  ;;
*)
  echo "MODE must be dry-run or enforce, got: $MODE" >&2
  exit 2
  ;;
esac

repo_dir=$WORKDIR/repo
metrics=$TEXTFILE_DIR/automerge-gate.prom

log() { echo "$(date -u +%FT%TZ) $*"; }

api() {
  if [ "$MODE" = enforce ]; then
    curl -fsS -K - "$FORGEJO_URL/api/v1/$1" <<<"header = \"Authorization: token $(cat "$TOKEN_FILE")\""
  else
    curl -fsS "$FORGEJO_URL/api/v1/$1"
  fi
}

record() {
  local lane=$1 action=$2 subject=$3
  log "lane=$lane action=$action mode=$MODE $subject"
  local key="automerge_gate_decisions_total{lane=\"$lane\",action=\"$action\",mode=\"$MODE\"}"
  local tmp
  tmp=$(mktemp "$TEXTFILE_DIR/.automerge-gate.XXXXXX")
  {
    echo '# TYPE automerge_gate_decisions_total counter'
    { [ -f "$metrics" ] && grep -v '^#' "$metrics" || true; } |
      awk -v k="$key" '$1 == k { $2 += 1; found = 1 } { print } END { if (!found) print k, 1 }'
  } >"$tmp"
  chmod 644 "$tmp"
  mv "$tmp" "$metrics"
}

g() { git -C "$repo_dir" "$@"; }

signing_git() {
  g -c gpg.format=ssh -c user.signingkey="$SIGNING_KEY" -c commit.gpgsign=true \
    -c user.name="$BOT_NAME" -c user.email="$BOT_EMAIL" "$@"
}

fetch_base() {
  if [ ! -d "$repo_dir" ]; then
    mkdir -p "$WORKDIR"
    git init -q --bare "$repo_dir"
    g remote add origin "$FORGEJO_URL/$REPO.git"
  fi
  g fetch -q origin "+refs/heads/$BASE_BRANCH:refs/remotes/origin/$BASE_BRANCH" "$@"
}

changed_lane() { g diff --no-renames --name-only "$@" | "$CLASSIFY_PR"; }

all_signed() {
  local commit
  for commit in $(g rev-list "$1..$2"); do
    g -c gpg.ssh.allowedSignersFile="$ALLOWED_SIGNERS" verify-commit "$commit" 2>/dev/null || return 1
  done
}

ci_green() {
  local status context
  status=$(api "repos/$REPO/commits/$1/status") || return 1
  while IFS= read -r context; do
    [ -n "$context" ] || continue
    jq -e --arg c "$context" 'any(.statuses[]?; .context == $c and .status == "success")' \
      <<<"$status" >/dev/null || return 1
  done <<<"$REQUIRED_CONTEXTS"
}

scratch_worktree() {
  local wt
  wt=$(mktemp -d "$WORKDIR/wt.XXXXXX")
  g worktree add -q --detach "$wt" "$1"
  echo "$wt"
}

drop_worktree() { g worktree remove --force "$1"; }

consider_pr() {
  local pr=$1 number sha head_ref base_ref head_repo base_repo title draft
  number=$(jq -r .number <<<"$pr")
  sha=$(jq -r .head.sha <<<"$pr")
  head_ref=$(jq -r .head.ref <<<"$pr")
  base_ref=$(jq -r .base.ref <<<"$pr")
  head_repo=$(jq -r .head.repo.full_name <<<"$pr")
  base_repo=$(jq -r .base.repo.full_name <<<"$pr")
  title=$(jq -r .title <<<"$pr")
  draft=$(jq -r '.draft // false' <<<"$pr")
  local subject="pr=#$number sha=$sha"

  if [ "$draft" = true ] || [[ $title == WIP:* ]]; then
    log "skip draft $subject"
    return
  fi
  if [ "$base_ref" != "$BASE_BRANCH" ] || [ "$head_repo" != "$REPO" ] || [ "$base_repo" != "$REPO" ]; then
    log "skip foreign base or fork $subject"
    return
  fi

  fetch_base "+refs/pull/$number/head:refs/gate/pr/$number"
  if [ "$(g rev-parse "refs/gate/pr/$number")" != "$sha" ]; then
    log "skip head moved since the API listing $subject"
    return
  fi

  local base=refs/remotes/origin/$BASE_BRANCH lane
  lane=$(changed_lane "$base...$sha") || lane=B
  if [ "$lane" != A ]; then
    record B skip-human "$subject"
    return
  fi
  if ! ci_green "$sha"; then
    record A wait-ci "$subject"
    return
  fi

  if g merge-base --is-ancestor "$base" "$sha" && all_signed "$base" "$sha"; then
    if [ "$MODE" = enforce ]; then
      g push -q origin "$sha:refs/heads/$BASE_BRANCH"
    fi
    record A merge "$subject"
    merged=1
    return
  fi

  if [ "$MODE" = dry-run ]; then
    record A rebase-resign "$subject"
    return
  fi
  local wt
  wt=$(scratch_worktree "$sha")
  if ! signing_git -C "$wt" rebase -q --force-rebase --onto "$base" "$(g merge-base "$base" "$sha")"; then
    signing_git -C "$wt" rebase --abort || true
    drop_worktree "$wt"
    record A conflict "$subject"
    return
  fi
  g -C "$wt" push -q --force-with-lease="refs/heads/$head_ref:$sha" origin "HEAD:refs/heads/$head_ref"
  drop_worktree "$wt"
  record A rebase-resign "$subject"
}

run_once() {
  local prs pr merged=0
  prs=$(api "repos/$REPO/pulls?state=open&limit=50")
  while IFS= read -r pr; do
    consider_pr "$pr"
    if [ "$merged" = 1 ]; then
      break
    fi
  done < <(jq -c 'sort_by(.number)[]' <<<"$prs")
}

revert_commit() {
  local sha=$1 subject="revert=$1"
  fetch_base
  local base=refs/remotes/origin/$BASE_BRANCH
  if ! g merge-base --is-ancestor "$sha" "$base"; then
    record B revert-refused "$subject not on $BASE_BRANCH"
    return 1
  fi
  if [ "$(g rev-list --parents -n1 "$sha" | wc -w)" -ne 2 ]; then
    record B revert-refused "$subject is not a single-parent commit"
    return 1
  fi
  local lane
  lane=$(changed_lane "$sha^" "$sha") || lane=B
  if [ "$lane" != A ]; then
    record B revert-refused "$subject touches human-required paths"
    return 1
  fi
  if [ "$MODE" = enforce ]; then
    local wt
    wt=$(scratch_worktree "$base")
    signing_git -C "$wt" revert --no-edit "$sha"
    g -C "$wt" push -q origin "HEAD:refs/heads/$BASE_BRANCH"
    drop_worktree "$wt"
  fi
  record A revert "$subject"
}

case "${1:-}" in
run) run_once ;;
revert-commit)
  [ $# -eq 2 ] || {
    echo "usage: $0 revert-commit <sha>" >&2
    exit 2
  }
  revert_commit "$2"
  ;;
*)
  echo "usage: $0 run | revert-commit <sha>" >&2
  exit 2
  ;;
esac
