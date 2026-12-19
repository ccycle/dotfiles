#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
python3 -I - <<'PY'
import sys

sys.path.insert(0, ".")
import measure

assert measure.verdict("deployments", 5, 8) == "improved"
assert measure.verdict("deployments", 8, 5) == "worse"
assert measure.verdict("lead_time_median_hours", 5, 8) == "worse"
assert measure.verdict("change_failure_rate", 0.4, 0.2) == "improved"
assert measure.verdict("rework_rate", 0.2, 0.2) == "flat"
assert measure.verdict("time_to_restore_median_hours", None, 1) == "no_data"
assert measure.verdict("endpoints_probed_ratio", 0.5, 0.9) == "improved"

from datetime import datetime, timedelta, timezone

now = datetime(2026, 12, 20, tzinfo=timezone.utc)
rows = [
    {"number": 1, "merged": now - timedelta(days=100), "lead_hours": 2.0, "rework": False},
    {"number": 2, "merged": now - timedelta(days=20), "lead_hours": 30.0, "rework": False},
    {"number": 3, "merged": now - timedelta(days=3), "lead_hours": 0.5, "rework": True},
    {"number": 4, "merged": now - timedelta(days=1), "lead_hours": 800.0, "rework": False},
]
text = measure.prometheus_text(rows, {2}, now)
lines = set(text.splitlines())
for expected in [
    'dora_pr_deployments{window="7d"} 2',
    'dora_pr_deployments{window="365d"} 4',
    'dora_pr_rework_rate{window="7d"} 0.5',
    'dora_pr_change_failure_rate{window="7d"} 0.0',
    'dora_pr_change_failure_rate{window="30d"} 0.5',
    'dora_pr_lead_time_window_seconds{window="30d",percentile="50"} 108000',
    "dora_pr_merged_total 4",
    "dora_pr_rework_total 1",
    "dora_pr_changes_total 3",
    "dora_pr_failed_changes_total 1",
    'dora_pr_lead_time_seconds_bucket{le="3600"} 1',
    'dora_pr_lead_time_seconds_bucket{le="2592000"} 3',
    'dora_pr_lead_time_seconds_bucket{le="+Inf"} 4',
]:
    assert expected in lines, (expected, text)
def pr(number, days, rework, scopes, files):
    return {"number": number, "merged": now - timedelta(days=days), "rework": rework, "scopes": scopes, "files": files}

def failed_numbers(change_days, rework_days, change_scopes, rework_scopes, change_files, rework_files):
    rows = [pr(1, change_days, False, change_scopes, change_files), pr(2, rework_days, True, rework_scopes, rework_files)]
    return [c["number"] for c in measure.classify(rows)[2]]

assert failed_numbers(10, 5, {"a"}, {"a"}, {"f"}, {"f", "g"}) == [1]
assert failed_numbers(10, 5, {"a"}, {"a"}, {"f"}, {"g"}) == []
assert failed_numbers(10, 5, {"a"}, {"b"}, {"f"}, {"f"}) == []
assert failed_numbers(20, 5, {"a"}, {"a"}, {"f"}, {"f"}) == []

empty = measure.prometheus_text([], set(), now)
assert "dora_pr_rework_rate{" not in empty and "dora_pr_change_failure_rate{" not in empty, empty
print("ok")
PY
