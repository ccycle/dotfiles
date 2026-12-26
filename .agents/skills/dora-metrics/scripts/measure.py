#!/usr/bin/env python3
import argparse
import json
import re
import ssl
import statistics
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter, defaultdict
from datetime import datetime, timedelta, timezone
from pathlib import Path

FORGEJO_API = "https://forgejo.mac-mini-m4-pro.internal/api/v1/repos/ccycle/dotfiles"
FORGEJO_PULLS = f"{FORGEJO_API}/pulls"
LEAD_TIME_STAGES = ("pr_creation_wait", "rework", "final_ci", "merge_wait")
STAGE_SUM_TOLERANCE_HOURS = 0.005 * (len(LEAD_TIME_STAGES) + 1)
REWORK_SUBJECT = re.compile(r"^(fix|revert)(\(|!|:)|^Revert ")
SCOPE = re.compile(r"^[a-z]+\(([^)]+)\)")
COMIN_GENERATION = re.compile(r'time="([^"]+)".*a generation is available for deployment with commit ([0-9a-f]{40})')
FAILED_CHANGE_WINDOW = timedelta(days=7)
STALE_ALERT_AGE = timedelta(hours=24)
PROMETHEUS_STEP_SECONDS = 300
PROMETHEUS_WINDOW = timedelta(days=30)
PROBE_STEP_SECONDS = 3600

UNVERIFIED_TLS = ssl.create_default_context()
UNVERIFIED_TLS.check_hostname = False
UNVERIFIED_TLS.verify_mode = ssl.CERT_NONE


def get_json(url):
    with urllib.request.urlopen(url, timeout=30, context=UNVERIFIED_TLS) as response:
        return json.load(response)


def parse_time(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def commit_exists(sha):
    return subprocess.run(["git", "cat-file", "-e", f"{sha}^{{commit}}"], capture_output=True).returncode == 0


def hours(delta):
    return round(delta.total_seconds() / 3600, 2)


def summarize(values):
    if not values:
        return {"count": 0}
    ordered = sorted(values)
    return {
        "count": len(ordered),
        "median": round(statistics.median(ordered), 2),
        "p90": round(ordered[min(len(ordered) - 1, int(len(ordered) * 0.9))], 2),
        "max": round(ordered[-1], 2),
    }


def merged_pulls():
    pulls, page = [], 1
    while batch := get_json(f"{FORGEJO_PULLS}?state=closed&limit=50&page={page}"):
        pulls += [p for p in batch if p["merged"] and p["base"]["ref"] == "main"]
        page += 1
    return sorted(pulls, key=lambda p: p["merged_at"])


def pull_commits(previous_sha, sha):
    log = git("log", "--format=%H%x09%aI%x09%s", f"{previous_sha}..{sha}")
    return [dict(zip(("sha", "authored", "subject"), line.split("\t", 2))) for line in log.splitlines()]


def scopes(commits):
    found = set()
    for commit in commits:
        if match := SCOPE.match(commit["subject"]):
            found |= {re.split(r"[/:]", s.strip())[0] for s in match.group(1).split(",")}
    return found


def comin_generation_times(log_path):
    first_seen = {}
    for line in Path(log_path).read_text().splitlines():
        if match := COMIN_GENERATION.search(line):
            first_seen.setdefault(match.group(2), parse_time(match.group(1)))
    return first_seen


def alert_runs(prometheus):
    end = datetime.now(timezone.utc)
    start = end - PROMETHEUS_WINDOW
    query = urllib.parse.urlencode(
        {
            "query": 'ALERTS{alertstate="firing"}',
            "start": start.timestamp(),
            "end": end.timestamp(),
            "step": PROMETHEUS_STEP_SECONDS,
        }
    )
    series = get_json(f"{prometheus}/api/v1/query_range?{query}")["data"]["result"]
    runs = []
    for s in series:
        label = f"{s['metric']['alertname']}/{s['metric'].get('job', '')}"
        stamps = [float(t) for t, _ in s["values"]]
        run_start = previous = stamps[0]
        for stamp in stamps[1:] + [None]:
            if stamp is not None and stamp - previous <= 2 * PROMETHEUS_STEP_SECONDS:
                previous = stamp
                continue
            ongoing = end.timestamp() - previous <= 2 * PROMETHEUS_STEP_SECONDS
            runs.append({"label": label, "start": run_start, "end": previous, "ongoing": ongoing})
            if stamp is not None:
                run_start = previous = stamp
    return runs


def firing_alert_runs(prometheus):
    runs = alert_runs(prometheus)
    return {
        "resolved_hours": summarize([round((r["end"] - r["start"]) / 3600, 2) for r in runs if not r["ongoing"]]),
        "ongoing": sorted(f"{r['label']}: {(r['end'] - r['start']) / 3600:.0f}h" for r in runs if r["ongoing"]),
    }


def ci_tasks():
    tasks, page = [], 1
    while batch := get_json(f"{FORGEJO_API}/actions/tasks?limit=50&page={page}")["workflow_runs"]:
        tasks += batch
        page += 1
    by_branch, branch_of_sha = defaultdict(list), {}
    for task in tasks:
        by_branch[task["head_branch"]].append(task)
        branch_of_sha[task["head_sha"]] = task["head_branch"]
    return by_branch, branch_of_sha


def commit_statuses(sha):
    statuses, page = [], 1
    while batch := get_json(f"{FORGEJO_API}/commits/{sha}/statuses?limit=50&page={page}"):
        statuses += batch
        page += 1
    return statuses


def lead_time_stages(first_commit, created, merged, sha, statuses, branch_tasks):
    job_done = {}
    for status in statuses:
        if status["status"] != "pending":
            done = parse_time(status["created_at"])
            job_done[status["context"]] = max(done, job_done.get(status["context"], done))
    if not job_done:
        return None
    ci_start = min(parse_time(s["created_at"]) for s in statuses)
    slowest = max(job_done, key=job_done.get)
    bounds = [first_commit]
    for moment in (created, ci_start, job_done[slowest], merged):
        bounds.append(min(max(moment, bounds[-1]), merged))
    return {
        "stages": {name: hours(end - start) for name, start, end in zip(LEAD_TIME_STAGES, bounds, bounds[1:])},
        "ci_runs": len({sha} | {t["head_sha"] for t in branch_tasks if first_commit <= parse_time(t["created_at"]) <= merged}),
        "slowest_ci_job": slowest,
        "slowest_ci_job_hours": hours(job_done[slowest] - ci_start),
    }


def pull_rows():
    pulls = merged_pulls()
    tasks_by_branch, branch_of_sha = ci_tasks()
    rows, missing = [], []
    for previous, pull in zip(pulls, pulls[1:]):
        if not (commit_exists(previous["merge_commit_sha"]) and commit_exists(pull["merge_commit_sha"])):
            missing.append(pull["number"])
            continue
        commits = pull_commits(previous["merge_commit_sha"], pull["merge_commit_sha"])
        if not commits:
            missing.append(pull["number"])
            continue
        merged = parse_time(pull["merged_at"])
        first_commit = min(parse_time(c["authored"]) for c in commits)
        lead_hours = hours(merged - first_commit)
        sha = pull["merge_commit_sha"]
        stages = lead_time_stages(
            first_commit,
            parse_time(pull["created_at"]),
            merged,
            sha,
            commit_statuses(sha),
            tasks_by_branch[branch_of_sha.get(sha)],
        )
        assert stages is None or abs(sum(stages["stages"].values()) - lead_hours) <= STAGE_SUM_TOLERANCE_HOURS, (
            pull["number"],
            lead_hours,
            stages,
        )
        rows.append(
            {
                "number": pull["number"],
                "merged": merged,
                "sha": pull["merge_commit_sha"],
                "previous_sha": previous["merge_commit_sha"],
                "lead_hours": lead_hours,
                "ci": stages,
                "rework": all(REWORK_SUBJECT.match(c["subject"]) for c in commits),
                "scopes": scopes(commits),
                "files": set(git("diff", "--name-only", "--no-renames", previous["merge_commit_sha"], pull["merge_commit_sha"]).splitlines()),
            }
        )
    return rows, missing


def classify(rows):
    changes = [r for r in rows if not r["rework"]]
    reworks = [r for r in rows if r["rework"]]
    failed = [
        c
        for c in changes
        if any(
            c["merged"] < r["merged"] <= c["merged"] + FAILED_CHANGE_WINDOW
            and c["scopes"] & r["scopes"]
            and c["files"] & r["files"]
            for r in reworks
        )
    ]
    return changes, reworks, failed


def stage_breakdown(rows):
    staged = [r for r in rows if r["ci"]]
    if not staged:
        return {"pulls": 0}
    tail_floor = summarize([r["lead_hours"] for r in staged])["p90"]
    tail = [r for r in staged if r["lead_hours"] >= tail_floor]
    tail_hours = sum(r["lead_hours"] for r in tail)
    jobs = defaultdict(list)
    for r in staged:
        jobs[r["ci"]["slowest_ci_job"]].append(r["ci"]["slowest_ci_job_hours"])
    return {
        "pulls": len(staged),
        "stages": {
            name: summarize([r["ci"]["stages"][name] for r in staged])
            | {"share_of_p90_tail": round(sum(r["ci"]["stages"][name] for r in tail) / tail_hours, 3) if tail_hours else None}
            for name in LEAD_TIME_STAGES
        },
        "ci_runs_per_pull": summarize([r["ci"]["ci_runs"] for r in staged]),
        "slowest_ci_jobs": {
            name: {"pulls": len(durations), "median_hours": round(statistics.median(durations), 2)}
            for name, durations in sorted(jobs.items(), key=lambda item: -len(item[1]))
        },
    }


def stage_rows(rows):
    return [
        {
            "number": r["number"],
            "merged": r["merged"].isoformat(),
            "lead_hours": r["lead_hours"],
            "ci_runs": r["ci"]["ci_runs"],
            "slowest_ci_job": r["ci"]["slowest_ci_job"],
            **r["ci"]["stages"],
        }
        for r in rows
        if r["ci"]
    ]


def dora(args):
    rows, missing = pull_rows()
    changes, reworks, failed = classify(rows)
    weeks = Counter(r["merged"].strftime("%G-W%V") for r in rows)
    result = {
        "window": {"first_merge": rows[0]["merged"].isoformat(), "last_merge": rows[-1]["merged"].isoformat()},
        "pulls_measured": len(rows),
        "pulls_skipped_no_commits_on_main": missing,
        "deployment_frequency_per_week": {
            "median": statistics.median(weeks.values()),
            "last_4_weeks": [weeks[w] for w in sorted(weeks)[-4:]],
        },
        "lead_time_first_commit_to_merge_hours": summarize([r["lead_hours"] for r in rows]),
        "lead_time_stages_hours": stage_breakdown(rows) | {"pulls_without_final_ci_run": [r["number"] for r in rows if not r["ci"]]},
        "lead_time_stages_by_pull": stage_rows(rows),
        "rework_rate": round(len(reworks) / len(rows), 3),
        "change_failure_rate": round(len(failed) / len(changes), 3),
        "failed_change_pulls": [c["number"] for c in failed],
    }
    if args.comin_log:
        seen = comin_generation_times(args.comin_log)
        result["merge_to_comin_pickup_hours"] = summarize(
            [hours(seen[r["sha"]] - r["merged"]) for r in rows if r["sha"] in seen]
        )
    result["time_to_restore"] = {host: firing_alert_runs(prometheus_url(host)) for host in args.host}
    print(json.dumps(result, indent=2))


PROMETHEUS_WINDOWS = {"7d": timedelta(days=7), "30d": timedelta(days=30), "90d": timedelta(days=90), "365d": timedelta(days=365)}
LEAD_TIME_BUCKETS_SECONDS = tuple(h * 3600 for h in (1, 4, 12, 24, 72, 168, 336, 720))


def prometheus_text(rows, failed_numbers, now):
    lines = [
        "# HELP dora_pr_deployments Merged PRs to main in the trailing window.",
        "# TYPE dora_pr_deployments gauge",
        "# HELP dora_pr_lead_time_window_seconds First commit to merge, per merged PR in the trailing window.",
        "# TYPE dora_pr_lead_time_window_seconds gauge",
        "# HELP dora_pr_lead_time_stage_seconds One stage of first commit to merge, per merged PR in the trailing window.",
        "# TYPE dora_pr_lead_time_stage_seconds gauge",
        "# HELP dora_pr_rework_rate Share of merged PRs in the trailing window made only of fix/revert commits.",
        "# TYPE dora_pr_rework_rate gauge",
        "# HELP dora_pr_change_failure_rate Share of non-rework PRs in the trailing window followed within 7 days by a same-scope rework PR.",
        "# TYPE dora_pr_change_failure_rate gauge",
    ]
    for window, length in PROMETHEUS_WINDOWS.items():
        in_window = [r for r in rows if r["merged"] > now - length]
        changes = [r for r in in_window if not r["rework"]]
        lines.append(f'dora_pr_deployments{{window="{window}"}} {len(in_window)}')
        lead = summarize([r["lead_hours"] for r in in_window])
        for percentile, key in (("50", "median"), ("90", "p90")):
            if key in lead:
                lines.append(f'dora_pr_lead_time_window_seconds{{window="{window}",percentile="{percentile}"}} {round(lead[key] * 3600)}')
        for stage in LEAD_TIME_STAGES:
            durations = summarize([r["ci"]["stages"][stage] for r in in_window if r["ci"]])
            for percentile, key in (("50", "median"), ("90", "p90")):
                if key in durations:
                    lines.append(
                        f'dora_pr_lead_time_stage_seconds{{window="{window}",stage="{stage}",percentile="{percentile}"}} {round(durations[key] * 3600)}'
                    )
        if in_window:
            lines.append(f'dora_pr_rework_rate{{window="{window}"}} {round(sum(r["rework"] for r in in_window) / len(in_window), 3)}')
        if changes:
            failed = sum(r["number"] in failed_numbers for r in changes)
            lines.append(f'dora_pr_change_failure_rate{{window="{window}"}} {round(failed / len(changes), 3)}')
    lines += [
        "# HELP dora_pr_merged_total Merged PRs to main measured since the first one.",
        "# TYPE dora_pr_merged_total counter",
        f"dora_pr_merged_total {len(rows)}",
        "# HELP dora_pr_rework_total Merged PRs made only of fix/revert commits.",
        "# TYPE dora_pr_rework_total counter",
        f"dora_pr_rework_total {sum(r['rework'] for r in rows)}",
        "# HELP dora_pr_changes_total Merged PRs that are not rework.",
        "# TYPE dora_pr_changes_total counter",
        f"dora_pr_changes_total {sum(not r['rework'] for r in rows)}",
        "# HELP dora_pr_failed_changes_total Non-rework PRs followed within 7 days by a same-scope rework PR.",
        "# TYPE dora_pr_failed_changes_total counter",
        f"dora_pr_failed_changes_total {len(failed_numbers)}",
        "# HELP dora_pr_lead_time_seconds First commit to merge per merged PR.",
        "# TYPE dora_pr_lead_time_seconds histogram",
    ]
    for le in LEAD_TIME_BUCKETS_SECONDS:
        lines.append(f'dora_pr_lead_time_seconds_bucket{{le="{le}"}} {sum(r["lead_hours"] * 3600 <= le for r in rows)}')
    lines += [
        f'dora_pr_lead_time_seconds_bucket{{le="+Inf"}} {len(rows)}',
        f"dora_pr_lead_time_seconds_sum {round(sum(r['lead_hours'] for r in rows) * 3600)}",
        f"dora_pr_lead_time_seconds_count {len(rows)}",
    ]
    return "\n".join(lines) + "\n"


def prometheus(args):
    rows, _ = pull_rows()
    _, _, failed = classify(rows)
    tmp = Path(args.out + ".tmp")
    tmp.write_text(prometheus_text(rows, {c["number"] for c in failed}, datetime.now(timezone.utc)))
    tmp.rename(args.out)


WEEKLY_METRICS = {
    "deployments": +1,
    "lead_time_median_hours": -1,
    "lead_time_p90_hours": -1,
    "change_failure_rate": -1,
    "rework_rate": -1,
    "time_to_restore_median_hours": -1,
    "alerts_firing_over_24h": -1,
    "endpoints_probed_ratio": +1,
    "feature_dirs_per_pull_median": -1,
    "changed_profiles_per_pull_median": -1,
}
WEEKLY_STAGE_PULLS = 60
WEEKLY_TEMPLATE = Path(__file__).with_name("weekly.html")
WEEKLY_PLACEHOLDER = "__WEEKLY_JSON__"


def verdict(metric, previous, latest):
    if previous is None or latest is None:
        return "no_data"
    if previous == latest:
        return "flat"
    return "improved" if (latest - previous) * WEEKLY_METRICS[metric] > 0 else "worse"


def median_or_none(values):
    return round(statistics.median(values), 2) if values else None


def week_starts(first, now):
    start = (first - timedelta(days=first.weekday())).replace(hour=0, minute=0, second=0, microsecond=0)
    while start <= now:
        yield start
        start += timedelta(days=7)


def probe_sample_times(prometheus):
    end = datetime.now(timezone.utc)
    query = urllib.parse.urlencode(
        {
            "query": "probe_success",
            "start": (end - PROMETHEUS_WINDOW).timestamp(),
            "end": end.timestamp(),
            "step": PROBE_STEP_SECONDS,
        }
    )
    series = get_json(f"{prometheus}/api/v1/query_range?{query}")["data"]["result"]
    return {s["metric"]["instance"].rstrip("/"): [float(t) for t, _ in s["values"]] for s in series}


def weekly(args):
    rows, _ = pull_rows()
    for r in rows:
        r["merged"] = r["merged"].astimezone()
    changes, _, failed = classify(rows)
    failed_numbers = {c["number"] for c in failed}
    blast = {}
    if args.blast_radius:
        blast = {r["sha"]: r["changed_profiles"] for r in json.loads(Path(args.blast_radius).read_text())["pulls"]}
    runs = [run for host in args.host for run in alert_runs(prometheus_url(host))]
    portal = {
        host: [
            e.rstrip("/")
            for e in nix_eval(".", f'cs: map (e: e.url) cs."{host}".config.services.caddy.portalEntries', False)
        ]
        for host in args.host
    }
    probe_times = {host: probe_sample_times(prometheus_url(host)) for host in args.host}
    portal_total = sum(len(urls) for urls in portal.values())
    now = datetime.now().astimezone()
    alert_window_start = (now - PROMETHEUS_WINDOW).timestamp()

    weeks = []
    for start in week_starts(rows[0]["merged"], now):
        end = start + timedelta(days=7)
        in_week = [r for r in rows if start <= r["merged"] < end]
        week_changes = [r for r in changes if start <= r["merged"] < end]
        has_alert_data = start.timestamp() >= alert_window_start
        observed_at = min(end, now).timestamp()
        week = {
            "week": start.strftime("%G-W%V"),
            "start": start.date().isoformat(),
            "complete": end <= now,
            "deployments": len(in_week),
            "lead_time_median_hours": median_or_none([r["lead_hours"] for r in in_week]),
            "lead_time_p90_hours": summarize([r["lead_hours"] for r in in_week]).get("p90"),
            "change_failure_rate": round(sum(r["number"] in failed_numbers for r in week_changes) / len(week_changes), 3)
            if week_changes
            else None,
            "rework_rate": round(sum(r["rework"] for r in in_week) / len(in_week), 3) if in_week else None,
            "time_to_restore_median_hours": median_or_none(
                [
                    (run["end"] - run["start"]) / 3600
                    for run in runs
                    if not run["ongoing"] and start.timestamp() <= run["end"] < end.timestamp()
                ]
            )
            if has_alert_data
            else None,
            "alerts_firing_over_24h": sum(
                run["start"] <= observed_at - STALE_ALERT_AGE.total_seconds() and (run["ongoing"] or run["end"] >= observed_at)
                for run in runs
            )
            if has_alert_data
            else None,
            "endpoints_probed_ratio": round(
                sum(
                    any(start.timestamp() <= t < end.timestamp() for t in probe_times[host].get(url, []))
                    for host, urls in portal.items()
                    for url in urls
                )
                / portal_total,
                3,
            )
            if has_alert_data
            else None,
            "feature_dirs_per_pull_median": median_or_none(
                [len(changed_feature_dirs(r["previous_sha"], r["sha"])) for r in in_week]
            ),
            "changed_profiles_per_pull_median": median_or_none(
                [len(blast[r["sha"][:7]]) for r in in_week if blast.get(r["sha"][:7]) is not None]
            )
            if blast
            else None,
        }
        weeks.append(week)

    complete = [w for w in weeks if w["complete"]]
    previous, latest = complete[-2], complete[-1]
    result = {
        "weeks": weeks,
        "latest_vs_previous": {
            "previous_week": previous["week"],
            "latest_week": latest["week"],
            "metrics": {
                m: {"previous": previous[m], "latest": latest[m], "verdict": verdict(m, previous[m], latest[m])}
                for m in WEEKLY_METRICS
            },
        },
        "lead_time_stages": stage_breakdown(rows),
        "pulls": stage_rows(rows)[-WEEKLY_STAGE_PULLS:],
        "directions": {m: "higher_is_better" if d > 0 else "lower_is_better" for m, d in WEEKLY_METRICS.items()},
    }
    if args.html:
        template = WEEKLY_TEMPLATE.read_text()
        assert WEEKLY_PLACEHOLDER in template, f"{WEEKLY_TEMPLATE} lost its {WEEKLY_PLACEHOLDER} placeholder"
        Path(args.html).write_text(template.replace(WEEKLY_PLACEHOLDER, json.dumps(result).replace("</", "<\\/")))
    print(json.dumps(result, indent=2))


def prometheus_url(host):
    return f"https://prometheus.{host}.internal"


def nix_eval(flake_ref, apply, failure_is_data):
    out = subprocess.run(
        ["nix", "eval", "--impure", "--json", f"{flake_ref}#darwinConfigurations", "--apply", apply],
        capture_output=True,
        text=True,
    )
    if out.returncode == 0:
        return json.loads(out.stdout)
    if failure_is_data:
        return None
    sys.exit(f"nix eval failed for {flake_ref}:\n{out.stderr}")


SYSTEM_DRV_PATHS = """
cs: builtins.listToAttrs (builtins.concatMap (name:
  let v = cs.${name}; in
  if v ? system then [ { inherit name; value = v.system.drvPath; } ]
  else if v ? aarch64-darwin then [ { name = "${name}.aarch64-darwin"; value = v.aarch64-darwin.system.drvPath; } ]
  else [ ]) (builtins.attrNames cs))
"""


def changed_feature_dirs(before, after):
    return sorted(
        {
            path.split("/")[1]
            for path in git("diff", "--name-only", before, after).splitlines()
            if path.startswith("modules/") and path.count("/") >= 2
        }
    )


def blast_radius(args):
    shas = [p["merge_commit_sha"] for p in merged_pulls()][-(args.pulls + 1) :]
    root = git("rev-parse", "--show-toplevel").strip()
    drv_paths = {}
    for sha in shas:
        drv_paths[sha] = nix_eval(f"git+file://{root}?rev={sha}", SYSTEM_DRV_PATHS, failure_is_data=True)
        print(f"evaluated {sha[:7]}", file=sys.stderr)
    rows = []
    for before, after in zip(shas, shas[1:]):
        if drv_paths[before] is None or drv_paths[after] is None:
            rows.append({"sha": after[:7], "changed_profiles": None})
            continue
        changed = sorted(p for p in drv_paths[after] if drv_paths[after][p] != drv_paths[before].get(p))
        feature_dirs = changed_feature_dirs(before, after)
        rows.append(
            {
                "sha": after[:7],
                "changed_profiles": changed,
                "every_profile": changed == sorted(drv_paths[after]),
                "feature_dirs": feature_dirs,
            }
        )
    measured = [r for r in rows if r["changed_profiles"] is not None]
    print(
        json.dumps(
            {
                "pulls_measured": len(measured),
                "pulls_eval_failed": [r["sha"] for r in rows if r["changed_profiles"] is None],
                "changed_profiles_per_pull": summarize([len(r["changed_profiles"]) for r in measured]),
                "pulls_changing_every_profile": sum(1 for r in measured if r["every_profile"]),
                "pulls_by_changed_profile": dict(Counter(p for r in measured for p in r["changed_profiles"])),
                "pulls": rows,
            },
            indent=2,
        )
    )


def endpoint_is_up(url):
    try:
        with urllib.request.urlopen(url, timeout=10, context=UNVERIFIED_TLS) as response:
            return response.status < 500
    except urllib.error.HTTPError as error:
        return error.code < 500
    except OSError:
        return False


def detection(args):
    result = {}
    now = datetime.now(timezone.utc)
    for host in args.host:
        prometheus = prometheus_url(host)
        probed = {
            s["metric"].get("instance", "").rstrip("/")
            for s in get_json(f"{prometheus}/api/v1/series?match[]=probe_success")["data"]
        }
        endpoints = nix_eval(
            ".", f'cs: map (e: e.url) cs."{host}".config.services.caddy.portalEntries', failure_is_data=False
        )
        firing = [a for a in get_json(f"{prometheus}/api/v1/alerts")["data"]["alerts"] if a["state"] == "firing"]
        result[host] = {
            "endpoints": len(endpoints),
            "endpoints_probed": sum(1 for e in endpoints if e.rstrip("/") in probed),
            "endpoints_down_now": [e for e in endpoints if not endpoint_is_up(e)],
            "alerts_firing": len(firing),
            "alerts_firing_over_24h": sorted(
                f"{a['labels']['alertname']}/{a['labels'].get('job', '')}"
                for a in firing
                if now - parse_time(a["activeAt"]) > STALE_ALERT_AGE
            ),
        }
    print(json.dumps(result, indent=2))


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(required=True)
    p = sub.add_parser("dora")
    p.add_argument("--host", action="append", required=True)
    p.add_argument("--comin-log")
    p.set_defaults(run=dora)
    p = sub.add_parser("weekly")
    p.add_argument("--host", action="append", required=True)
    p.add_argument("--blast-radius")
    p.add_argument("--html")
    p.set_defaults(run=weekly)
    p = sub.add_parser("prometheus")
    p.add_argument("--out", required=True)
    p.set_defaults(run=prometheus)
    p = sub.add_parser("blast-radius")
    p.add_argument("--pulls", type=int, required=True)
    p.set_defaults(run=blast_radius)
    p = sub.add_parser("detection")
    p.add_argument("--host", action="append", required=True)
    p.set_defaults(run=detection)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
