#!/usr/bin/env bash
set -euo pipefail

contents_dir="$(cd "$(dirname "$0")/../../.." && pwd)"
if [ -n "${HERDR_ATTACHMENTS_BIN:-}" ]; then
  contents="$HERDR_ATTACHMENTS_BIN"
else
  cargo build --manifest-path "$contents_dir/Cargo.toml" --target-dir "$contents_dir/target" --quiet
  contents="$contents_dir/target/debug/herdr-attachments"
fi
root="$(mktemp -d)"
repo="$root/repo"
wt="$root/demo-feature"
git init -q -b main "$repo"
git -C "$repo" -c user.name=demo -c user.email=demo@example.invalid -c commit.gpgsign=false commit -q --allow-empty -m init
git -C "$repo" remote add origin https://github.com/demo/repo.git
mkdir "$root/bin"
cat >"$root/bin/gh" <<'EOF'
#!/usr/bin/env bash
if [ "${2:-}" = "view" ]; then
  jq '.[0]' "$PR_FIXTURE"
else
  cat "$PR_FIXTURE"
fi
EOF
chmod +x "$root/bin/gh"
export PATH="$root/bin:$PATH" HERDR_ATTACHMENTS_STATE_DIR="$root/state" HERDR_PLUGIN_CONFIG_DIR="$contents_dir" PR_FIXTURE="$root/pr.json"

herdr worktree create --cwd "$repo" --branch demo-feature --path "$wt" --label demo-feature --no-focus --trust-repository >/dev/null
"$contents" add --cwd "$wt" https://github.com/demo/repo/pull/398 >/dev/null 2>&1
"$contents" add --cwd "$wt" https://github.com/demo/repo/pull/398 >/dev/null
step() {
  local name="$1" state="$2" draft="$3" decision="$4" mergeable="$5" commenter="$6"
  jq -n --arg s "$state" --argjson d "$draft" --arg r "$decision" --arg m "$mergeable" --arg who "$commenter" '[{
    number: 398, title: "Demo", url: "https://github.com/demo/repo/pull/398",
    state: $s, isDraft: $d, reviewDecision: $r, mergeable: $m, author: {login: "me"},
    statusCheckRollup: [{__typename: "CheckRun", status: "COMPLETED", conclusion: "SUCCESS"}],
    comments: [{author: {login: $who}, createdAt: "2026-12-26T00:00:00Z"}], latestReviews: []
  }]' >"$PR_FIXTURE"
  "$contents" sync --force --cwd "$wt" >/dev/null
  tokens="$(herdr workspace list | jq -r '.result.workspaces[] | select(.label == "demo-feature") | .tokens | to_entries | map("\(.key)=\(.value)") | join(",")')"
  echo "pr_state $name tokens=$tokens"
  sleep 2
}
step draft OPEN true "" UNKNOWN me
step changes_requested OPEN false CHANGES_REQUESTED MERGEABLE me
step new_comments OPEN false APPROVED MERGEABLE reviewer
step mergeable OPEN false APPROVED MERGEABLE me
step merged MERGED false APPROVED UNKNOWN me
echo PR-STATE-DEMO-DONE
