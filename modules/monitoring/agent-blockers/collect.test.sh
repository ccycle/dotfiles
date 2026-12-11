#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

now="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
old="2000-01-01T00:00:00Z"

mkdir -p "$work/projects/-repo/session/subagents" "$work/brain/conv/.system_generated/logs"
cat >"$work/projects/-repo/session.jsonl" <<EOF
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"GH_TOKEN=s3cr3tvalue /usr/bin/curl -H x https://example.invalid"}},{"type":"tool_use","id":"t2","name":"Edit","input":{"file_path":"/x"}},{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"ls"}},{"type":"tool_use","id":"t4","name":"Bash","input":{"command":"rm -rf /"}},{"type":"tool_use","id":"t5","name":"AskUserQuestion","input":{}}]}}
{"type":"user","timestamp":"$now","permissionDecision":{"decision":"accept","source":"user_temporary","reasonCode":"hook:PreToolUse"},"message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}
{"type":"user","timestamp":"$now","permissionDecision":{"decision":"accept","source":"config","reasonType":"rule"},"message":{"content":[{"type":"tool_result","tool_use_id":"t2"}]}}
{"type":"user","timestamp":"$old","permissionDecision":{"decision":"reject","source":"hook","reasonCode":"hook:PreToolUse"},"message":{"content":[{"type":"tool_result","tool_use_id":"t3"}]}}
{"type":"user","timestamp":"$now","permissionDecision":{"decision":"reject","source":"config","reasonType":"classifier","reasonCode":"classifier:auto-mode"},"message":{"content":[{"type":"tool_result","tool_use_id":"t4"}]}}
{"type":"user","timestamp":"$now","permissionDecision":{"decision":"accept","source":"user_temporary","reasonCode":"unknown"},"message":{"content":[{"type":"tool_result","tool_use_id":"t5"}]}}
EOF
cat >"$work/projects/-repo/session/subagents/agent-a.jsonl" <<EOF
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"s1","name":"WebFetch","input":{"url":"https://example.invalid"}}]}}
{"type":"user","timestamp":"$now","permissionDecision":{"decision":"accept","source":"user_temporary","reasonCode":"unknown"},"message":{"content":[{"type":"tool_result","tool_use_id":"s1"}]}}
EOF
cat >"$work/brain/conv/.system_generated/logs/transcript_full.jsonl" <<EOF
{"type":"PLANNER_RESPONSE","step_index":0,"created_at":"$now","tool_calls":[{"name":"run_command","args":{"CommandLine":"API_KEY=hunter2 sops -d secrets.yaml"}},{"name":"read_file","args":{"AbsolutePath":"/x"}}]}
{"type":"GENERIC","status":"ERROR","step_index":1,"created_at":"$now","content":"Encountered error in step execution: tool call denied by pre-tool hook: no"}
{"type":"GENERIC","status":"ERROR","step_index":2,"created_at":"$now","content":"Encountered error in step execution: permission check failed for read_file \"/x\": request timed out"}
EOF

cat >"$work/herdr" <<'EOF'
#!/usr/bin/env bash
echo '{"result":{"agents":[{"agent":"claude","agent_status":"blocked","terminal_title":"secret title"},{"agent":"claude","agent_status":"working"},{"agent":"agy","agent_status":"blocked"}]}}'
EOF
chmod +x "$work/herdr"

run() {
  python3 "$here/collect.py" --herdr "$1" --claude-projects-dir "$work/projects" \
    --antigravity-brain-dir "$work/brain" --out "$work/out.prom"
}

expect() {
  grep -qxF -- "$1" "$work/out.prom" || {
    echo "missing line: $1" >&2
    cat "$work/out.prom" >&2
    exit 1
  }
}

run "$work/herdr"
expect 'herdr_up 1'
expect 'herdr_agents{agent="claude",status="blocked"} 1'
expect 'herdr_agents{agent="claude",status="working"} 1'
expect 'herdr_agents{agent="agy",status="blocked"} 1'
expect 'agent_tool_calls_24h{harness="claude-code"} 5'
expect 'agent_tool_calls_24h{harness="antigravity"} 2'
expect 'agent_permission_blocks_24h{harness="claude-code",outcome="ask",reason="hook:PreToolUse",tool="Bash",command="curl"} 1'
expect 'agent_permission_blocks_24h{harness="claude-code",outcome="ask",reason="unknown",tool="WebFetch",command=""} 1'
expect 'agent_permission_blocks_24h{harness="claude-code",outcome="deny",reason="classifier:auto-mode",tool="Bash",command="rm"} 1'
expect 'agent_permission_blocks_24h{harness="claude-code",outcome="question",reason="unknown",tool="AskUserQuestion",command=""} 1'
expect 'agent_permission_blocks_24h{harness="antigravity",outcome="deny",reason="hook",tool="run_command",command="sops"} 1'
expect 'agent_permission_blocks_24h{harness="antigravity",outcome="deny",reason="timeout",tool="read_file",command=""} 1'
[ "$(grep -c '^agent_permission_blocks_24h' "$work/out.prom")" -eq 6 ] || {
  echo "expected 6 block series; the config-approved Edit and the day-old ls denial must not count" >&2
  exit 1
}
if grep -qE 's3cr3tvalue|hunter2|secret title|example\.invalid' "$work/out.prom"; then
  echo "command arguments or terminal titles leaked into the metrics" >&2
  exit 1
fi

run false
expect 'herdr_up 0'
if grep -q '^herdr_agents{' "$work/out.prom"; then
  echo "herdr_agents must be absent when herdr does not answer" >&2
  exit 1
fi

echo "collect.test.sh: ok"
