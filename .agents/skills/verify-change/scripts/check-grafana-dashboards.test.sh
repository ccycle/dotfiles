#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
script="$here/check-grafana-dashboards.py"
repo="$(git -C "$here" rev-parse --show-toplevel)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

check() {
  local name="$1" dir="$2" expected="$3" pattern="${4:-}"
  python3 "$script" "$dir" >"$work/out" 2>&1
  local actual=$?
  if [ "$actual" != "$expected" ]; then
    echo "FAIL $name: expected exit $expected, got $actual"
    cat "$work/out"
    failures=$((failures + 1))
  elif [ -n "$pattern" ] && ! grep -qF -- "$pattern" "$work/out"; then
    echo "FAIL $name: output lacks '$pattern'"
    cat "$work/out"
    failures=$((failures + 1))
  else
    echo "ok   $name"
  fi
}

fixture() {
  local dir="$work/$1"
  mkdir -p "$dir"
  cat >"$dir/a.json"
  echo "$dir"
}

check "repository dashboards pass" "$repo/modules/monitoring/grafana/dashboards" 0

ok_panel='{"id": 1, "title": "Lead time", "type": "stat", "targets": [{"expr": "histogram_quantile(0.5, sum by (le) (increase(x_bucket[1d])))", "legendFormat": "{{instance}}"}]}'
check "valid fixture passes" "$(fixture valid <<<"{\"uid\": \"a\", \"panels\": [$ok_panel]}")" 0

check "malformed JSON fails" "$(fixture malformed <<<'{"uid": "a",')" 1 "invalid JSON"

dir="$(fixture dup-uid <<<'{"uid": "same", "panels": []}')"
echo '{"uid": "same", "panels": []}' >"$dir/b.json"
check "duplicate uid across files fails" "$dir" 1 "duplicate dashboard uid 'same'"

check "duplicate panel id inside a collapsed row fails" "$(
  fixture dup-id <<JSON
{"uid": "a", "panels": [$ok_panel, {"id": 2, "title": "Row", "type": "row", "collapsed": true, "panels": [{"id": 1, "title": "Nested", "type": "timeseries"}]}]}
JSON
)" 1 "duplicate panel id"

check "empty title fails" "$(fixture no-title <<<'{"uid": "a", "panels": [{"id": 1, "title": "", "type": "stat"}]}')" 1 "empty or missing title"

check '{{peer}} legend on a $peer query fails' "$(
  fixture peer <<'JSON'
{"uid": "a", "panels": [{"id": 1, "title": "Deploys", "type": "timeseries", "targets": [{"expr": "comin_deployment_info{peer=~\"$peer\"}", "legendFormat": "{{peer}}"}]}]}
JSON
)" 1 "legendFormat uses {{peer}}"

check "histogram_quantile without by (le) fails" "$(
  fixture hq <<'JSON'
{"uid": "a", "panels": [{"id": 1, "title": "Lead", "type": "stat", "targets": [{"expr": "histogram_quantile(0.5, increase(dora_pr_lead_time_seconds_bucket[$__range]))"}]}]}
JSON
)" 1 "histogram_quantile without by (le)"

[ "$failures" -eq 0 ]
