#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "usage: $0 <pages-of-50-runs> [verify-run-id]" >&2
  exit 2
}
[[ $# -ge 1 && $1 =~ ^[0-9]+$ ]] || usage
pages=$1
run=${2:-}
api=https://forgejo.mac-mini-m4-pro.internal/api/v1/repos/ccycle/dotfiles

runs=$(for p in $(seq 1 "$pages"); do curl -fsS "$api/actions/runs?limit=50&page=$p"; done | jq -s '[.[].workflow_runs[]]')

echo "== queue (created->started) and run (started->stopped) per workflow, successful runs =="
jq -r '
  def t: sub("(?<o>[+-][0-9]{2}):(?<m>[0-9]{2})$"; "Z") | fromdate;
  def pct(p): sort | .[(length * p) | floor];
  [.[] | select(.status == "success") | {w: .workflow_id, q: ((.started|t) - (.created|t)), r: ((.stopped|t) - (.started|t)), c: .created}]
  | group_by(.w)[]
  | "\(.[0].w)\tn=\(length)\trun p50=\(map(.r)|pct(0.5))s p90=\(map(.r)|pct(0.9))s max=\(map(.r)|max)s\tqueue p50=\(map(.q)|pct(0.5))s p90=\(map(.q)|pct(0.9))s max=\(map(.q)|max)s\tsince \(map(.c)|min)"
' <<<"$runs"

echo "== push -> every workflow green, per commit =="
jq -r '
  def t: sub("(?<o>[+-][0-9]{2}):(?<m>[0-9]{2})$"; "Z") | fromdate;
  ([.[].workflow_id] | unique | length) as $nw
  | [.[] | select(.status == "success")] | group_by(.commit_sha)
  | map(select(length == $nw) | ((map(.stopped|t) | max) - (map(.created|t) | min))) | sort
  | "n=\(length) p50=\(.[length/2|floor])s p90=\(.[length*0.9|floor])s max=\(.[-1])s"
' <<<"$runs"

echo "== runs that overlapped the previous one (0 means the runner executes one job at a time) =="
jq -r '
  def t: sub("(?<o>[+-][0-9]{2}):(?<m>[0-9]{2})$"; "Z") | fromdate;
  [.[] | select(.stopped | startswith("1970") | not) | {s: (.started|t), e: (.stopped|t)}] | sort_by(.s) as $a
  | [range(1; $a|length) as $i | select($a[$i].s < $a[$i-1].e)] | "\(length) of \($a|length)"
' <<<"$runs"

[[ -n $run ]] || run=$(jq -r '[.[] | select(.workflow_id == "verify.yaml" and .status == "success")][0].id' <<<"$runs")
job=$(curl -fsS "$api/actions/runs/$run/jobs" | jq -r '.[0].id')
echo "== phase durations in verify run $run (from each phase header to the next) =="
curl -fsS "$api/actions/jobs/$job/logs" |
  grep -E '^\S+ (=== |⭐ Run|🎉|🏁)' |
  awk '{ split(substr($1,12,12), a, ":"); t = a[1]*3600 + a[2]*60 + a[3]; $1 = ""
           if (n) printf "%6.1fs %s\n", t - p, name; p = t; name = $0; n++ }'
