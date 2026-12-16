#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: route.sh --weight light|heavy --prometheus <url>

Pick the agent kind and model for a task from the remaining subscription quota
in Prometheus (agent:quota_remaining_ratio, agent:quota_resets_at_seconds).
Prints JSON: {"kind", "model" (null = the agent's default), "candidates"}.

Candidates, in order: claude, agy (Gemini group), agy (Claude/GPT group),
opencode. A candidate is skipped when any quota window is at least 90% used
or has no data. A light task, or any task on a candidate whose 5h window is
at least 70% used or whose weekly use runs ahead of the elapsed week, gets
that candidate's light model.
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

jq -n \
  --argjson rem "$(query 'agent:quota_remaining_ratio')" \
  --argjson res "$(query 'agent:quota_resets_at_seconds')" \
  --arg weight "$weight" \
  --argjson now "$(date +%s)" '
  def window_key: "\(.metric.agent)/\(.metric.group)/\(.metric.window)";
  def by_key: map({(window_key): (.value[1] | tonumber)}) | add // {};
  ($rem | by_key) as $r
  | ($res | by_key) as $t
  | [
      {kind: "claude", quota: "claude-code/claude", light: "sonnet", heavy: null},
      {kind: "agy", quota: "agy/gemini", light: "gemini-4-hydrogen-medium", heavy: "gemini-4-carbon-high"},
      {kind: "agy", quota: "agy/3p", light: "claude-sonnet-5-5-medium", heavy: "claude-opus-5-5-medium"},
      {kind: "opencode", quota: null, light: null, heavy: null}
    ]
  | map(
      if .quota == null then . + {ok: true, pressured: false, why: "no quota"}
      else
        .quota as $q
        | [$r | to_entries[] | select(.key | startswith($q + "/"))
            | {window: (.key | split("/")[2]), used: (1 - .value), reset: $t[.key]}] as $ws
        | if $ws == [] then . + {ok: false, pressured: false, why: "no quota data"}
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
    }'
