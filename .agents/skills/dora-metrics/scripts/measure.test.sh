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
    {"number": 1, "merged": now - timedelta(days=400), "lead_hours": 1.0, "rework": False, "ci": None},
    {"number": 2, "merged": now - timedelta(days=100), "lead_hours": 2.0, "rework": False, "ci": None},
    {"number": 3, "merged": now - timedelta(days=20), "lead_hours": 30.0, "rework": False, "ci": None},
    {"number": 4, "merged": now - timedelta(days=3), "lead_hours": 0.5, "rework": True, "ci": None},
    {"number": 5, "merged": now - timedelta(days=1, microseconds=100000), "lead_hours": 800.0, "rework": False, "ci": None},
]
text = measure.prometheus_text(rows, {3}, now)
lines = text.splitlines()
line_set = set(lines)
for expected in [
    f'dora_pr_merged_timestamp_seconds{{pr="2"}} {int((now - timedelta(days=100)).timestamp())}',
    f'dora_pr_merged_timestamp_seconds{{pr="3"}} {int((now - timedelta(days=20)).timestamp())}',
    f'dora_pr_merged_timestamp_seconds{{pr="4"}} {int((now - timedelta(days=3)).timestamp())}',
    f'dora_pr_merged_timestamp_seconds{{pr="5"}} {int((now - timedelta(days=1, microseconds=100000)).timestamp())}',
    'dora_pr_lead_time_seconds{pr="2"} 7200',
    'dora_pr_lead_time_seconds{pr="3"} 108000',
    'dora_pr_lead_time_seconds{pr="4"} 1800',
    'dora_pr_lead_time_seconds{pr="5"} 2880000',
    'dora_pr_rework{pr="2"} 0',
    'dora_pr_rework{pr="3"} 0',
    'dora_pr_rework{pr="4"} 1',
    'dora_pr_rework{pr="5"} 0',
    'dora_pr_failed_change{pr="2"} 0',
    'dora_pr_failed_change{pr="3"} 1',
    'dora_pr_failed_change{pr="5"} 0',
]:
    assert expected in line_set, (expected, text)

assert 'pr="1"' not in text, text
assert 'dora_pr_failed_change{pr="4"}' not in text, text
for removed in [
    "dora_pr_deployments",
    "dora_pr_lead_time_window_seconds",
    "dora_pr_rework_rate",
    "dora_pr_change_failure_rate",
    "dora_pr_merged_total",
    "dora_pr_rework_total",
    "dora_pr_changes_total",
    "dora_pr_failed_changes_total",
    "dora_pr_lead_time_seconds_bucket",
]:
    assert removed not in text, (removed, text)

sample_families = [line.split("{", 1)[0] for line in lines if not line.startswith("#")]
seen_families = []
for family in sample_families:
    if not seen_families or seen_families[-1] != family:
        assert family not in seen_families, f"interleaved metric family {family}: {lines}"
        seen_families.append(family)
assert seen_families == [
    "dora_pr_merged_timestamp_seconds",
    "dora_pr_lead_time_seconds",
    "dora_pr_rework",
    "dora_pr_failed_change",
], seen_families

def pr(number, days, rework, scopes, files):
    return {"number": number, "merged": now - timedelta(days=days), "rework": rework, "scopes": scopes, "files": files}

def failed_numbers(change_days, rework_days, change_scopes, rework_scopes, change_files, rework_files):
    rows = [pr(1, change_days, False, change_scopes, change_files), pr(2, rework_days, True, rework_scopes, rework_files)]
    return [c["number"] for c in measure.classify(rows)[2]]

assert failed_numbers(10, 5, {"a"}, {"a"}, {"f"}, {"f", "g"}) == [1]
assert failed_numbers(10, 5, {"a"}, {"a"}, {"f"}, {"g"}) == []
assert failed_numbers(10, 5, {"a"}, {"b"}, {"f"}, {"f"}) == []
assert failed_numbers(20, 5, {"a"}, {"a"}, {"f"}, {"f"}) == []

def status(context, state, at):
    return {"context": context, "status": state, "created_at": at}

def task(sha, created):
    return {"head_sha": sha, "created_at": created}

t = measure.parse_time
pr490_statuses = [
    status("Verify", "pending", "2026-12-26T12:17:13+09:00"),
    status("Verify", "pending", "2026-12-26T12:18:15+09:00"),
    status("Verify", "success", "2026-12-26T12:19:54+09:00"),
    status("TUI snapshots", "pending", "2026-12-26T12:17:13+09:00"),
    status("TUI snapshots", "success", "2026-12-26T12:28:26+09:00"),
]
pr490_tasks = [
    task("earlier", "2026-12-26T12:05:00+09:00"),
    task("merge", "2026-12-26T12:17:13+09:00"),
    task("same-branch-name-reused-by-an-older-pr", "2026-11-01T00:00:00+09:00"),
]
first, opened, merged = t("2026-12-26T11:58:48+09:00"), t("2026-12-26T11:59:00+09:00"), t("2026-12-26T12:28:42+09:00")
ci = measure.lead_time_stages(first, opened, merged, "merge", pr490_statuses, pr490_tasks)
assert ci["stages"] == {"pr_creation_wait": 0.0, "rework": 0.3, "final_ci": 0.19, "merge_wait": 0.0}, ci
assert ci["ci_runs"] == 2 and ci["slowest_ci_job"] == "TUI snapshots", ci
assert abs(sum(ci["stages"].values()) - measure.hours(merged - first)) <= measure.STAGE_SUM_TOLERANCE_HOURS
assert measure.lead_time_stages(first, opened, merged, "merge", pr490_statuses, [])["ci_runs"] == 1

pushed_before_open = measure.lead_time_stages(
    t("2026-12-26T10:00:00Z"), t("2026-12-26T12:00:00Z"), t("2026-12-26T13:00:00Z"), "s",
    [status("Verify", "pending", "2026-12-26T11:00:00Z"), status("Verify", "success", "2026-12-26T12:30:00Z")], [],
)
assert pushed_before_open["stages"] == {"pr_creation_wait": 2.0, "rework": 0.0, "final_ci": 0.5, "merge_wait": 0.5}, pushed_before_open
assert measure.lead_time_stages(first, opened, merged, "merge", pr490_statuses[:2], pr490_tasks) is None

staged = rows[4] | {"ci": ci, "lead_hours": measure.hours(merged - first)}
staged_text = set(measure.prometheus_text(rows[:4] + [staged], set(), now).splitlines())
assert 'dora_pr_lead_time_stage_seconds{pr="5",stage="rework"} 1080' in staged_text, staged_text
assert 'dora_pr_lead_time_stage_seconds{pr="4"' not in "\n".join(staged_text), staged_text
assert measure.stage_breakdown([staged])["stages"]["rework"]["share_of_p90_tail"] == round(0.3 / staged["lead_hours"], 3)

empty = measure.prometheus_text([], set(), now)
assert all(line.startswith("#") for line in empty.splitlines()), empty
print("ok")
PY
