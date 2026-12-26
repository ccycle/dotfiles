#!/usr/bin/env bash
set -euo pipefail

attachments_dir="$(cd "$(dirname "$0")/../../.." && pwd)"
if [ -n "${HERDR_ATTACHMENTS_BIN:-}" ]; then
  bin="$HERDR_ATTACHMENTS_BIN"
else
  cargo build --manifest-path "$attachments_dir/Cargo.toml" --quiet
  bin="$attachments_dir/target/debug/herdr-attachments"
fi
root="$(mktemp -d)"
repo="$root/repo"
git init -q -b main "$repo"
git -C "$repo" remote add origin https://github.com/demo/repo.git
mkdir "$root/bin" "$root/prs"
cat >"$root/bin/gh" <<'GH'
#!/usr/bin/env bash
cat "$PR_FIXTURES/${3##*/}.json"
GH
chmod +x "$root/bin/gh"

pr() {
  local n="$1" state="$2" decision="$3" mergeable="$4" check="$5" commenter="$6" draft="${7:-false}"
  jq -n --argjson draft "$draft" --arg s "$state" --arg d "$decision" --arg m "$mergeable" --arg c "$check" --arg who "$commenter" '{
    state: $s, isDraft: $draft, reviewDecision: $d, mergeable: $m, author: {login: "me"},
    statusCheckRollup: [{__typename: "CheckRun", status: "COMPLETED", conclusion: $c}],
    comments: [{author: {login: $who}, createdAt: "2026-12-26T00:00:00Z"}],
    latestReviews: []
  }' >"$root/prs/$n.json"
}
pr 101 OPEN CHANGES_REQUESTED MERGEABLE SUCCESS me
pr 102 OPEN APPROVED MERGEABLE SUCCESS reviewer
pr 103 OPEN APPROVED CONFLICTING SUCCESS me
pr 104 OPEN APPROVED MERGEABLE FAILURE me
pr 105 OPEN REVIEW_REQUIRED MERGEABLE SUCCESS me
pr 106 OPEN APPROVED MERGEABLE SUCCESS me
pr 107 MERGED APPROVED UNKNOWN SUCCESS me
pr 108 OPEN "" UNKNOWN SUCCESS me true

export PATH="$root/bin:$PATH" PR_FIXTURES="$root/prs" HERDR_ATTACHMENTS_STATE_DIR="$root/state" HERDR_PLUGIN_CONFIG_DIR="$attachments_dir"
for n in 101 102 103 104 105 106 107 108; do
  "$bin" add --cwd "$repo" --kind pr "https://github.com/demo/repo/pull/$n" >/dev/null
done
exec "$bin" picker --cwd "$repo"
