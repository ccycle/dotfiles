#!/usr/bin/env python3
import json
import re
import sys
from pathlib import Path

LE_AGGREGATION = re.compile(r"\bby\s*\([^)]*\ble\b[^)]*\)")


def walk_panels(panels):
    for panel in panels:
        yield panel
        yield from walk_panels(panel.get("panels", []))


def histogram_quantile_args(expr):
    for match in re.finditer(r"histogram_quantile\s*\(", expr):
        depth, start = 1, match.end()
        for i in range(start, len(expr)):
            depth += {"(": 1, ")": -1}.get(expr[i], 0)
            if depth == 0:
                yield expr[start:i]
                break


def check_dashboard(path, dashboard):
    errors = []
    seen_ids = {}
    for panel in walk_panels(dashboard.get("panels", [])):
        where = f"{path}: panel {panel.get('id')!r} ({panel.get('title')!r})"
        if "id" not in panel:
            errors.append(f"{where}: missing panel id")
        elif panel["id"] in seen_ids:
            errors.append(f"{where}: duplicate panel id, also used by {seen_ids[panel['id']]!r}")
        else:
            seen_ids[panel["id"]] = panel.get("title")
        for key in ("title", "type"):
            if not panel.get(key):
                errors.append(f"{where}: empty or missing {key}")
        for target in panel.get("targets", []):
            expr = target.get("expr", "")
            if '"$peer"' in expr and "{{peer}}" in target.get("legendFormat", ""):
                errors.append(
                    f"{where}: legendFormat uses {{{{peer}}}} on a peer=~\"$peer\" query; "
                    "this host's own series have no peer label, so Grafana prints the literal {{peer}}. "
                    "Use a label every series carries (e.g. {{instance}}) or a fixed legend."
                )
            for args in histogram_quantile_args(expr):
                if not LE_AGGREGATION.search(args):
                    errors.append(
                        f"{where}: histogram_quantile without by (le) aggregation in {expr!r}; "
                        "wrap the buckets in sum by (le) (...)."
                    )
    return errors


def main(dashboards_dir):
    files = sorted(Path(dashboards_dir).glob("*.json"))
    if not files:
        sys.exit(f"No dashboard JSON found in {dashboards_dir}")
    errors = []
    uids = {}
    for path in files:
        try:
            dashboard = json.loads(path.read_text())
        except json.JSONDecodeError as e:
            errors.append(f"{path}: invalid JSON: {e}")
            continue
        uid = dashboard.get("uid")
        if not uid:
            errors.append(f"{path}: missing dashboard uid")
        elif uid in uids:
            errors.append(f"{path}: duplicate dashboard uid {uid!r}, also in {uids[uid]}")
        else:
            uids[uid] = path
        errors += check_dashboard(path, dashboard)
    for error in errors:
        print(f"  {error}", file=sys.stderr)
    if errors:
        sys.exit(f"Grafana dashboard check failed ({len(errors)} problem(s)).")
    print(f"Grafana dashboard check passed ({len(files)} dashboard(s)).")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(f"usage: {sys.argv[0]} <dashboards-dir>")
    main(sys.argv[1])
