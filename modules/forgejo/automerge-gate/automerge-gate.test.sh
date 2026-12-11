#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
SANDBOX="$(mktemp -d)"
trap 'rm -rf "$SANDBOX"' EXIT
failures=0
check() {
  local name=$1
  shift
  if "$@"; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

export HOME=$SANDBOX/home GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
mkdir -p "$HOME" "$SANDBOX/bin" "$SANDBOX/api" "$SANDBOX/textfile" "$SANDBOX/forge/o"

ssh-keygen -q -t ed25519 -N '' -C agent -f "$SANDBOX/agent_key"
ssh-keygen -q -t ed25519 -N '' -C bot -f "$SANDBOX/bot_key"
{
  echo "agent@test namespaces=\"git\" $(cat "$SANDBOX/agent_key.pub")"
  echo "bot@test namespaces=\"git\" $(cat "$SANDBOX/bot_key.pub")"
} >"$SANDBOX/allowed_signers"
echo token >"$SANDBOX/token"

cat >"$SANDBOX/bin/curl" <<'CURL'
#!/bin/sh
for arg; do url=$arg; done
f="$API_DIR/$(printf %s "${url#*/api/v1/}" | tr '/?&=' '____')"
[ -f "$f" ] || exit 22
cat "$f"
CURL
chmod +x "$SANDBOX/bin/curl"
export PATH="$SANDBOX/bin:$PATH" API_DIR=$SANDBOX/api

FORGE=$SANDBOX/forge/o/r.git
git init -q --bare -b main "$FORGE"
SRC=$SANDBOX/src
git init -q -b main "$SRC"
s() { git -C "$SRC" -c user.name=agent -c user.email=agent@test "$@"; }
signed() { s -c gpg.format=ssh -c user.signingkey="$SANDBOX/agent_key" commit -q -S "$@"; }
change() {
  mkdir -p "$SRC/$(dirname "$1")"
  echo "$2" >"$SRC/$1"
  s add "$1"
}

change README.md init
signed -m init
change modules/zsh/zshrc v1
signed -m "zsh change on main"
ZSH_ON_MAIN=$(s rev-parse HEAD)
s push -q "$FORGE" main

pr() {
  local number=$1 branch=$2 path=$3 sign=$4
  s checkout -q -b "$branch" main
  change "$path" "pr$number"
  if [ "$sign" = signed ]; then signed -m "pr $number"; else s commit -q -m "pr $number"; fi
  local sha
  sha=$(s rev-parse HEAD)
  s push -q "$FORGE" "$sha:refs/pull/$number/head" "$sha:refs/heads/$branch"
  s checkout -q main
  eval "PR${number}_SHA=$sha"
}
pr 1 zsh-tweak modules/zsh/zshrc signed
pr 2 rules-pending modules/monitoring/prometheus-rules.yml signed
pr 3 dash-unsigned modules/monitoring/grafana/dashboards/a.json unsigned
pr 4 draft-tests modules/immich/tests/a.spec.ts signed
pr 5 dash-signed modules/monitoring/grafana/dashboards/b.json signed
pr 6 scrape-signed modules/monitoring/scrape/x.yml signed

pr_json() {
  jq -n --argjson n "$1" --arg sha "$2" --arg ref "$3" --argjson draft "${4:-false}" \
    '{number: $n, title: "t", draft: $draft, head: {sha: $sha, ref: $ref, repo: {full_name: "o/r"}}, base: {ref: "main", repo: {full_name: "o/r"}}}'
}
{
  pr_json 6 "$PR6_SHA" scrape-signed
  pr_json 1 "$PR1_SHA" zsh-tweak
  pr_json 2 "$PR2_SHA" rules-pending
  pr_json 3 "$PR3_SHA" dash-unsigned
  pr_json 4 "$PR4_SHA" draft-tests true
  pr_json 5 "$PR5_SHA" dash-signed
} | jq -s . >"$SANDBOX/api/repos_o_r_pulls_state_open_limit_50"
status() {
  jq -n --arg s "$2" '{state: $s, statuses: [{context: "Verify / Build (push)", status: $s}, {context: "Lint (push)", status: "success"}]}' \
    >"$SANDBOX/api/repos_o_r_commits_$1_status"
}
for n in 1 3 5 6; do status "$(eval echo "\$PR${n}_SHA")" success; done
status "$PR2_SHA" pending

gate() {
  env MODE="$1" FORGEJO_URL="file://$SANDBOX/forge" REPO=o/r BASE_BRANCH=main \
    REQUIRED_CONTEXTS="Verify / Build (push)
Lint (push)" \
    WORKDIR="$SANDBOX/work-$1" CLASSIFY_PR="$HERE/classify-pr.sh" \
    ALLOWED_SIGNERS="$SANDBOX/allowed_signers" TEXTFILE_DIR="$SANDBOX/textfile" \
    SIGNING_KEY="$SANDBOX/bot_key" TOKEN_FILE="$SANDBOX/token" BOT_NAME=automerge-bot BOT_EMAIL=bot@test \
    bash "$HERE/automerge-gate.sh" "${@:2}" >"$SANDBOX/out" 2>&1
}
logged() { grep -q -- "$1" "$SANDBOX/out"; }
fails() { ! "$@"; }
not_logged() { ! grep -q -- "$1" "$SANDBOX/out"; }
forge_main() { git -C "$FORGE" rev-parse main; }
metric() { grep -F "automerge_gate_decisions_total{$1}" "$SANDBOX/textfile/automerge-gate.prom" | awk '{print $2}'; }

check "dry-run run exits 0" gate dry-run run
check "lane B PR is left for a human" logged "lane=B action=skip-human mode=dry-run pr=#1 "
check "pending CI waits" logged "lane=A action=wait-ci mode=dry-run pr=#2 "
check "unsigned lane A PR would be re-signed" logged "lane=A action=rebase-resign mode=dry-run pr=#3 "
check "draft PR is skipped" logged "skip draft pr=#4 "
check "signed FF-able lane A PR would merge" logged "lane=A action=merge mode=dry-run pr=#5 "
check "at most one merge per run" not_logged "pr=#6 "
check "dry-run leaves main untouched" test "$(forge_main)" = "$ZSH_ON_MAIN"
check "dry-run pushes no branch" test "$(git -C "$FORGE" rev-parse dash-unsigned)" = "$PR3_SHA"
check "metric counts a dry-run merge" test "$(metric 'lane="A",action="merge",mode="dry-run"')" = 1
check "second dry-run run exits 0" gate dry-run run
check "metric counter increments across runs" test "$(metric 'lane="A",action="merge",mode="dry-run"')" = 2

check "enforce run exits 0" gate enforce run
check "enforce fast-forwards main to the exact CI-green SHA" test "$(forge_main)" = "$PR5_SHA"
rebased=$(git -C "$FORGE" rev-parse dash-unsigned)
check "enforce rebases the unsigned PR onto main" git -C "$FORGE" merge-base --is-ancestor "$ZSH_ON_MAIN" "$rebased"
check "rebased commit is bot-signed" git -C "$FORGE" -c gpg.ssh.allowedSignersFile="$SANDBOX/allowed_signers" verify-commit "$rebased"
check "rebased commit keeps the agent as author" test "$(git -C "$FORGE" log -1 --format=%an/%cn "$rebased")" = agent/automerge-bot

check "dry-run revert of a lane A commit exits 0" gate dry-run revert-commit "$PR5_SHA"
check "dry-run revert leaves main untouched" test "$(forge_main)" = "$PR5_SHA"
check "enforce revert of a lane A commit exits 0" gate enforce revert-commit "$PR5_SHA"
reverted=$(forge_main)
check "revert commit lands on main" test "$(git -C "$FORGE" rev-parse "$reverted^")" = "$PR5_SHA"
check "revert commit is bot-signed" git -C "$FORGE" -c gpg.ssh.allowedSignersFile="$SANDBOX/allowed_signers" verify-commit "$reverted"
check "revert undoes the change" test -z "$(git -C "$FORGE" ls-tree "$reverted" modules/monitoring/grafana/dashboards/b.json)"
check "revert of a lane B commit is refused" fails gate enforce revert-commit "$ZSH_ON_MAIN"
check "refusal is recorded" logged "lane=B action=revert-refused mode=enforce"
check "revert of a commit not on main is refused" fails gate enforce revert-commit "$PR6_SHA"
check "refused reverts leave main untouched" test "$(forge_main)" = "$reverted"

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s); last gate output:"
  cat "$SANDBOX/out"
  exit 1
}
