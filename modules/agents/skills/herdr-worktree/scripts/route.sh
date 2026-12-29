#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: route.sh --weight light|heavy --prometheus <url>

Pick the agent kind and model for a task from the remaining subscription quota
in Prometheus (agent:quota_remaining_ratio, agent:quota_resets_at_seconds).
Prints JSON: {"kind", "model" (null = the agent's default), "candidates"}.
Exits 1, still printing the JSON with "kind": null, when no candidate is ok.

Candidates, in order: claude, agy (Gemini group), agy (Claude/GPT group),
opencode on opencode/deepseek-v4.1-flash-free, then pi with the catalog's
codingAgentModel served by local llm-server (skipped when /v1/models does not list
it). A candidate is skipped when any quota window is at least 90% used or has
no data; opencode's only window is a rate limit recorded after a recent
provider 429, so opencode with no data counts as not limited. A light task, or
any task on a candidate whose 5h window is at least 70% used or whose weekly
use runs ahead of the elapsed week, gets that candidate's light model.
EOF
}

weight='' prom=''
while [ $# -gt 0 ]; do
  case "$1" in
  --weight) weight=${2:?--weight needs a value} ;;
  --prometheus) prom=${2:?--prometheus needs a value} ;;
  -h | --help)
    usage
    exit 0
    ;;
  *)
    usage >&2
    exit 2
    ;;
  esac
  shift 2
done
case "$weight" in light | heavy) ;; *)
  echo "route: --weight must be light or heavy" >&2
  exit 2
  ;;
esac
[ -n "$prom" ] || {
  echo "route: --prometheus is required" >&2
  exit 2
}

query() {
  curl -fsS "$prom/api/v1/query" --data-urlencode "query=$1" | jq -e '.data.result'
}

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
catalog="$script_dir/../../../../llm-server/catalog.json"
local_model='' local_base='' local_ok=false local_why='catalog not readable'
if [ -r "$catalog" ]; then
  local_model=$(jq -r '.codingAgentModel // empty' "$catalog" 2>/dev/null || true)
  local_base=$(jq -r '.provider.baseURL // empty' "$catalog" 2>/dev/null | sed 's|/v1$||')
  if [ -z "$local_model" ] || [ -z "$local_base" ]; then
    local_why='catalog has no codingAgentModel or provider.baseURL'
  elif models=$(curl -fsS --max-time 5 "$local_base/v1/models" 2>/dev/null); then
    if jq -e --arg m "$local_model" 'any(.data[]?; .id == $m)' <<<"$models" >/dev/null; then
      local_ok=true
      local_why="$local_model present at $local_base"
    else
      local_why="$local_model not listed by $local_base/v1/models"
    fi
  else
    local_why="$local_base unreachable"
  fi
fi

jq -n \
  --argjson rem "$(query 'agent:quota_remaining_ratio')" \
  --argjson res "$(query 'agent:quota_resets_at_seconds')" \
  --arg weight "$weight" \
  --argjson now "$(date +%s)" \
  --argjson local_ok "$local_ok" \
  --arg local_model "$local_model" \
  --arg local_why "$local_why" '
  def window_key: "\(.metric.agent)/\(.metric.group)/\(.metric.window)";
  ($res | map({(window_key): (.value[1] | tonumber)}) | add // {}) as $t
  | [
      {kind: "claude", quota: "claude-code/claude", light: "sonnet", heavy: null},
      {kind: "agy", quota: "agy/gemini", light: "gemini-4-hydrogen-medium", heavy: "gemini-4-carbon-high"},
      {kind: "agy", quota: "agy/3p", light: "claude-sonnet-5-5-medium", heavy: "claude-opus-5-5-medium"},
      {kind: "opencode", quota: "opencode/opencode/deepseek-v4.1-flash-free", no_data_ok: true,
       light: "opencode/deepseek-v4.1-flash-free", heavy: "opencode/deepseek-v4.1-flash-free"},
      {kind: "pi", quota: null, light: $local_model, heavy: $local_model}
    ]
  | map(
      if .quota == null then . + {ok: $local_ok, pressured: false, why: $local_why}
      else
        .quota as $q
        | [$rem[] | select("\(.metric.agent)/\(.metric.group)" == $q)
            | {window: .metric.window, used: (1 - (.value[1] | tonumber)), reset: $t[window_key]}] as $ws
        | if $ws == [] then
            if .no_data_ok then . + {ok: true, pressured: false, why: "no rate limit recorded"}
            else . + {ok: false, pressured: false, why: "no quota data"} end
          else . + {
            ok: all($ws[]; .used < 0.9),
            pressured: any($ws[];
              (.window == "5h" and .used >= 0.7)
              or (.window == "weekly" and .reset != null
                  and .used > 1 - (.reset - $now) / 604800)),
            why: ($ws | map("\(.window) \(.used * 100 | round)% used") | join(", "))
          }
          end
      end)
  | (map(select(.ok)) | first) as $pick
  | {
      kind: $pick.kind,
      model: (if $weight == "light" or $pick.pressured then $pick.light else $pick.heavy end),
      candidates: map({kind, quota, ok, pressured, why})
    }
  | ., if .kind == null then ("route: every candidate is limited or unavailable\n" | halt_error(1)) else empty end'
