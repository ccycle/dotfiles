#!/usr/bin/env bash
set -euo pipefail

root="${FOCUS_DEMO_ROOT:?FOCUS_DEMO_ROOT not set}"
bin="$root/plugin/bin/herdr-attachments"
repo="$root/repo"
wt="$root/focus-feature"

orig_ws="${HERDR_WORKSPACE_ID:?HERDR_WORKSPACE_ID not set}"
herdr plugin link "$root/plugin" >/dev/null

printf '{"state":"OPEN","isDraft":false,"mergeable":"MERGEABLE"}' >"$PR_FIXTURE"
ws_id="$(herdr worktree create --cwd "$repo" --branch focus-feature --path "$wt" --label focus-feature --no-focus --trust-repository | jq -r '.result.workspace_id // .result.workspace.workspace_id')"

GH_DELAY_SECS=0 "$bin" add --cwd "$wt" https://github.com/demo/repo/pull/412 >/dev/null
entry_file="$(find "$HERDR_ATTACHMENTS_STATE_DIR/entries" -name '*.json' | head -n 1)"
jq '.last_pr_sync_at = 0' "$entry_file" >"$entry_file.tmp" && mv "$entry_file.tmp" "$entry_file"

before_tokens="$(herdr workspace list | jq -r '.result.workspaces[] | select(.label == "focus-feature") | .tokens | to_entries | sort_by(.key) | map("\(.key)=\(.value)") | join(",")')"

printf '{"state":"MERGED","isDraft":false}' >"$PR_FIXTURE"
cat >"$root/bin/gh" <<'EOF'
#!/usr/bin/env bash
sleep 2
cat "$PR_FIXTURE"
EOF
chmod +x "$root/bin/gh"

herdr workspace focus "$ws_id" >/dev/null

seen_progress=""
for _ in $(seq 1 30); do
  toks="$(herdr workspace list | jq -r '.result.workspaces[] | select(.label == "focus-feature") | .tokens | to_entries | sort_by(.key) | map("\(.key)=\(.value)") | join(",")')"
  if [[ $toks == *"attachments_sync="* ]]; then
    seen_progress="$toks"
    break
  fi
  sleep 0.1
done

after_tokens=""
for _ in $(seq 1 50); do
  toks="$(herdr workspace list | jq -r '.result.workspaces[] | select(.label == "focus-feature") | .tokens | to_entries | sort_by(.key) | map("\(.key)=\(.value)") | join(",")')"
  if [[ $toks == *"pr_merged=PR#412"* ]] && [[ $toks != *"attachments_sync="* ]]; then
    after_tokens="$toks"
    break
  fi
  sleep 0.1
done

sleep 1
herdr workspace focus "$orig_ws" >/dev/null
echo "before_focus tokens=$before_tokens"
echo "during_sync tokens=$seen_progress"
echo "after_sync tokens=$after_tokens"
echo "FOCUS-SYNC-DEMO-DONE"
