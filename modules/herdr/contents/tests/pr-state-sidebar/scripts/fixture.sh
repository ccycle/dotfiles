#!/usr/bin/env bash
set -euo pipefail

contents="$(cd "$(dirname "$0")/../../.." && pwd)/contents.py"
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
export PATH="$root/bin:$PATH" HERDR_CONTENTS_STATE_DIR="$root/state" PR_FIXTURE="$root/pr.json"

herdr worktree create --cwd "$repo" --branch demo-feature --path "$wt" --label demo-feature --no-focus --trust-repository >/dev/null
python3 -I "$contents" add --cwd "$wt" https://github.com/demo/repo/pull/398 >/dev/null 2>&1
python3 -I "$contents" add --cwd "$wt" https://github.com/demo/repo/pull/398 >/dev/null
for step in "draft OPEN true" "open OPEN false" "merged MERGED false"; do
  read -r name state draft <<<"$step"
  printf '[{"number":398,"title":"Demo","url":"https://github.com/demo/repo/pull/398","state":"%s","isDraft":%s}]' "$state" "$draft" >"$PR_FIXTURE"
  python3 -I "$contents" sync --force --cwd "$wt" >/dev/null
  tokens="$(herdr workspace list | jq -r '.result.workspaces[] | select(.label == "demo-feature") | .tokens | to_entries | map("\(.key)=\(.value)") | join(",")')"
  echo "pr_state $name tokens=$tokens"
  sleep 2
done
echo PR-STATE-DEMO-DONE
