#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$tmp/pi/proj" "$tmp/brain/conv1/.system_generated/logs"
cat >"$tmp/pi/proj/s.jsonl" <<'EOF'
{"type":"session","id":"pi-1"}
{"type":"message","message":{"role":"assistant","model":"m1","usage":{"input":10,"output":2,"cacheRead":100,"cacheWrite":0,"cost":{"total":0.5}}}}
{"type":"message","message":{"role":"assistant","model":"m1","usage":{"input":5,"output":1,"cacheRead":0,"cacheWrite":3,"cost":{"total":0.25}}}}
EOF
cat >"$tmp/brain/conv1/.system_generated/logs/transcript.jsonl" <<'EOF'
{"type":"USER_INPUT","content":"hi"}
{"model":"gemini-4-hydrogen-high","input_tokens":1000000,"output_tokens":0,"cache_read_tokens":1000000}
{"model":"gemini-4-hydrogen-low","input_tokens":0,"output_tokens":1000000,"cache_read_tokens":0}
EOF
cat >"$tmp/agy" <<'EOF'
#!/bin/sh
echo '{"command":{"data":{"groups":[{"buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.25,"reset_time":"2026-12-16T15:51:10Z"},{"id":"3p-5h","window":"5h","remaining_fraction":1}]}]}}}'
EOF
chmod +x "$tmp/agy"

python3 -I - "$tmp/oc.db" <<'PY'
import sqlite3, sys, time
c = sqlite3.connect(sys.argv[1])
c.execute("CREATE TABLE session (id TEXT, model TEXT, tokens_input INT, tokens_output INT, tokens_cache_read INT, tokens_cache_write INT, time_updated INT)")
c.execute("INSERT INTO session VALUES ('oc-1', '{\"providerID\":\"opencode\",\"id\":\"m2\"}', 7, 1, 2, 3, ?)", (int((time.time() + 86400) * 1000),))
c.commit()
PY
python3 -I - "$tmp/oc2.db" <<'PY'
import sqlite3, sys, time
c = sqlite3.connect(sys.argv[1])
columns = "(id TEXT, model TEXT, tokens_input INT, tokens_output INT, tokens_cache_read INT, tokens_cache_write INT, time_updated INT)"
for table, row in (("session", "frozen-1"), ("session_v2", "oc-2")):
    c.execute(f"CREATE TABLE {table} {columns}")
    c.execute(f"INSERT INTO {table} VALUES (?, '{{\"id\":\"m2\"}}', 9, 1, 2, 3, ?)", (row, int((time.time() + 86400) * 1000)))
c.execute("CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, seq INT, time_created INT, time_updated INT, data TEXT)")
now_ms = int(time.time() * 1000)
for model, minutes_ago, message in (
    ("limited-free", 10, "Error from provider (Console): Rate limit exceeded. Please try again later."),
    ("limited-free", 20, "Error from provider (Console): Rate limit exceeded. Please try again later."),
    ("recovered-free", 61, "Error from provider (Console): Upstream request failed: [rate_limit_exceeded] Rate limit exceeded."),
    ("wrong-key", 5, "Incorrect API key provided"),
):
    data = f'{{"model":{{"providerID":"opencode","id":"{model}"}},"error":{{"type":"provider.error","message":"{message}"}}}}'
    c.execute("INSERT INTO session_message VALUES ('m', 's', 'assistant', 0, ?, ?, ?)", (now_ms - minutes_ago * 60000, now_ms - minutes_ago * 60000, data))
c.commit()
PY
limited_reset=$(($(date +%s) - 600 + 3600))
python3 -I "$here/aggregate.py" --opencode-db "$tmp/oc2.db" \
  --pi-sessions-dir "$tmp/pi" --agy-brain-dir "$tmp/brain" --out "$tmp/out2.prom" \
  --agy "$tmp/agy" --quota-header "$here/quota-header.prom" --agy-quota-out "$tmp/quota2.prom" \
  --opencode-quota-out "$tmp/oc-quota2.prom" \
  --subscription claude-code=20 --subscription agy=19.99

python3 -I "$here/aggregate.py" --opencode-db "$tmp/oc.db" \
  --pi-sessions-dir "$tmp/pi" --agy-brain-dir "$tmp/brain" --out "$tmp/out.prom" \
  --agy "$tmp/agy" --quota-header "$here/quota-header.prom" --agy-quota-out "$tmp/quota.prom" \
  --opencode-quota-out "$tmp/oc-quota.prom" \
  --subscription claude-code=20 --subscription agy=19.99

expect() {
  grep -qxF "$1" "$2" || {
    echo "FAIL: missing line: $1" >&2
    cat "$2" >&2
    exit 1
  }
}
expect 'token_usage_tokens_total{agent="opencode",session="oc-1",model="m2",type="input"} 7' "$tmp/out.prom"
expect 'token_usage_tokens_total{agent="pi",session="pi-1",model="m1",type="input"} 15' "$tmp/out.prom"
expect 'token_usage_tokens_total{agent="pi",session="pi-1",model="m1",type="cache_write"} 3' "$tmp/out.prom"
expect 'token_usage_tokens_total{agent="agy",session="conv1",model="gemini-4-hydrogen",type="cache_read"} 1000000' "$tmp/out.prom"
expect 'agent_subscription_usd_per_month{agent="claude-code"} 20' "$tmp/out.prom"
expect 'agent_subscription_usd_per_month{agent="agy"} 19.99' "$tmp/out.prom"
expect '# TYPE agent_subscription_usd_per_month gauge' "$tmp/out.prom"
expect 'agent_quota_remaining_ratio{agent="agy",group="gemini",window="weekly"} 0.25' "$tmp/quota.prom"
expect 'agent_quota_resets_at_seconds{agent="agy",group="gemini",window="weekly"} 1797436270' "$tmp/quota.prom"
expect 'agent_quota_remaining_ratio{agent="agy",group="3p",window="5h"} 1' "$tmp/quota.prom"
expect 'token_usage_tokens_total{agent="opencode",session="oc-2",model="m2",type="input"} 9' "$tmp/out2.prom"
expect 'agent_quota_remaining_ratio{agent="opencode",group="opencode/limited-free",window="rate-limit"} 0' "$tmp/oc-quota2.prom"
limited_reset_got=$(grep '^agent_quota_resets_at_seconds{agent="opencode",group="opencode/limited-free",window="rate-limit"} ' "$tmp/oc-quota2.prom" | cut -d' ' -f2)
if [ "${limited_reset_got:-0}" -lt $((limited_reset - 5)) ] || [ "$limited_reset_got" -gt $((limited_reset + 5)) ]; then
  echo "FAIL: an opencode rate limit must reset one hour after its latest error (~$limited_reset), got '$limited_reset_got'" >&2
  exit 1
fi
if grep -qE 'recovered-free|wrong-key' "$tmp/oc-quota2.prom"; then
  echo "FAIL: only rate-limit errors from the last hour may mark opencode limited" >&2
  cat "$tmp/oc-quota2.prom" >&2
  exit 1
fi
if grep -q '^agent_quota' "$tmp/oc-quota.prom"; then
  echo "FAIL: a database without session_message must emit no opencode quota" >&2
  exit 1
fi
if grep -q 'frozen-1' "$tmp/out2.prom"; then
  echo "FAIL: the frozen 1.x session table must be ignored once session_v2 exists" >&2
  exit 1
fi
if grep -q 'agent_quota_resets_at_seconds{agent="agy",group="3p"' "$tmp/quota.prom"; then
  echo "FAIL: bucket without reset_time must not emit resets_at" >&2
  exit 1
fi
if python3 -I "$here/aggregate.py" --opencode-db x --pi-sessions-dir x --agy-brain-dir x --out x \
  --agy x --quota-header x --agy-quota-out x --opencode-quota-out x --subscription claude-code=abc 2>/dev/null; then
  echo "FAIL: malformed --subscription must fail" >&2
  exit 1
fi
echo ok
