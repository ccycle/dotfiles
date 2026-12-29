#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

mkdir -p "$tmp/bin"
cat >"$tmp/bin/curl" <<'SH'
#!/bin/sh
case "$*" in
*agent:quota_remaining_ratio*) cat "$ROUTE_TEST_DIR/remaining.json" ;;
*agent:quota_resets_at_seconds*) cat "$ROUTE_TEST_DIR/resets.json" ;;
*v1/models*) cat "$ROUTE_TEST_DIR/models.json" ;;
*) exit 22 ;;
esac
SH
chmod +x "$tmp/bin/curl"
export PATH="$tmp/bin:$PATH" ROUTE_TEST_DIR="$tmp"
now=$(date +%s)

models() {
  local sep=''
  printf '{"data":[' >"$tmp/models.json"
  for id in "$@"; do
    printf '%s{"id":"%s"}' "$sep" "$id" >>"$tmp/models.json"
    sep=,
  done
  printf ']}' >>"$tmp/models.json"
}
models Qwen4-35B-A3B-MLX-4bit

series() {
  local metric=$1
  shift
  printf '{"data":{"result":['
  local sep=''
  for s in "$@"; do
    IFS=: read -r agent group window value <<<"$s"
    printf '%s{"metric":{"__name__":"%s","agent":"%s","group":"%s","window":"%s"},"value":[0,"%s"]}' \
      "$sep" "$metric" "$agent" "$group" "$window" "$value"
    sep=,
  done
  printf ']}}'
}

opencode_limited=''
quota() {
  local claude_5h_used=$1 claude_weekly_used=$2 gemini_weekly_used=$3 thirdparty_weekly_used=$4
  local claude_weekly_reset=$((now + ${5:-302400}))
  local opencode_series=()
  [ -z "$opencode_limited" ] || opencode_series=("opencode:opencode/deepseek-v4.1-flash-free:rate-limit:0")
  series agent:quota_remaining_ratio \
    "claude-code:claude:5h:$(echo "1 - $claude_5h_used" | bc -l)" \
    "claude-code:claude:weekly:$(echo "1 - $claude_weekly_used" | bc -l)" \
    "agy:gemini:weekly:$(echo "1 - $gemini_weekly_used" | bc -l)" \
    "agy:3p:weekly:$(echo "1 - $thirdparty_weekly_used" | bc -l)" \
    ${opencode_series[@]+"${opencode_series[@]}"} >"$tmp/remaining.json"
  series agent:quota_resets_at_seconds "claude-code:claude:weekly:$claude_weekly_reset" >"$tmp/resets.json"
}

expect() {
  local name=$1 weight=$2 want=$3 got
  got=$("$here/route.sh" --weight "$weight" --prometheus http://stub 2>/dev/null | jq -r '"\(.kind) \(.model // "default")"')
  if [ "$got" = "$want" ]; then echo "ok   $name"; else
    echo "FAIL $name: want '$want', got '$got'"
    failures=$((failures + 1))
  fi
}

quota 0.1 0.2 0 0
expect "fresh quota: light task goes to claude sonnet" light "claude sonnet"
expect "fresh quota: heavy task keeps claude's default model" heavy "claude default"

quota 0.69 0.2 0 0
expect "claude 5h at 69% keeps the heavy model" heavy "claude default"
quota 0.7 0.2 0 0
expect "claude 5h at 70% downgrades heavy to sonnet" heavy "claude sonnet"

quota 0.1 0.6 0 0 302400
expect "weekly 60% used with half the week left is ahead of pace" heavy "claude sonnet"
quota 0.1 0.4 0 0 302400
expect "weekly 40% used with half the week left is on pace" heavy "claude default"

quota 0.1 0.9 0 0
expect "claude weekly at 90% falls back to agy gemini (heavy)" heavy "agy gemini-4-carbon-high"
expect "claude weekly at 90% falls back to agy gemini (light)" light "agy gemini-4-hydrogen-medium"

quota 0.1 0.95 0.9 0
expect "gemini group exhausted falls back to agy claude/gpt group" heavy "agy claude-opus-5-5-medium"

quota 0.95 0.2 0.95 0.95
expect "every subscription exhausted and opencode not rate limited picks opencode before pi" heavy "opencode opencode/deepseek-v4.1-flash-free"
expect "opencode not rate limited, light task also pins the hosted model" light "opencode opencode/deepseek-v4.1-flash-free"

opencode_limited=1
quota 0.1 0.2 0 0
expect "opencode rate limited does not affect an earlier candidate" heavy "claude default"
quota 0.95 0.2 0.95 0.95
expect "every subscription exhausted and opencode rate limited falls back to pi on the catalog's coding model" heavy "pi Qwen4-35B-A3B-MLX-4bit"
expect "every candidate but pi limited, light task also uses the catalog's coding model" light "pi Qwen4-35B-A3B-MLX-4bit"

models NemoChonk-Nano-95B-A7B-Preview-oQ3e-mtp
expect "every candidate limited and the local model absent picks nothing" heavy "null default"
if "$here/route.sh" --weight heavy --prometheus http://stub >/dev/null 2>&1; then
  echo "FAIL every candidate limited exits non-zero"
  failures=$((failures + 1))
else echo "ok   every candidate limited exits non-zero"; fi

rm "$tmp/models.json"
expect "every candidate limited and llm-server unreachable picks nothing" heavy "null default"
models Qwen4-35B-A3B-MLX-4bit
opencode_limited=''

series agent:quota_remaining_ratio "agy:gemini:weekly:1" >"$tmp/remaining.json"
series agent:quota_resets_at_seconds >"$tmp/resets.json"
expect "claude without quota data is skipped" light "agy gemini-4-hydrogen-medium"

if "$here/route.sh" --weight medium --prometheus http://stub >/dev/null 2>&1; then
  echo "FAIL unknown weight is refused"
  failures=$((failures + 1))
else echo "ok   unknown weight is refused"; fi

[ "$failures" -eq 0 ]
