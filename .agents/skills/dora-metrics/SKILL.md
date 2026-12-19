---
name: dora-metrics
description: Measure this repo's DORA metrics, PR blast radius, and service monitoring coverage. Use for "DORA metrics", change failure rate, profile coupling, or unmonitored/down services.
---

# DORA Metrics

Why these metrics and how they relate is in [design.md](design.md).

## Requirements

- Run from a checkout of this repo with `origin/main` fetched (`git fetch origin`), on a tailnet device that reaches `forgejo.mac-mini-m4-pro.internal` and `prometheus.<host>.internal`.
- `--comin-log` needs read access to that host's `/var/log/comin.log`, so pass it only on a host running comin.

## Commands

```bash
s=.agents/skills/dora-metrics/scripts/measure.py
$s dora --host mac-mini-m4-pro --host mac-mini-m4 --comin-log /var/log/comin.log
$s detection --host mac-mini-m4-pro --host mac-mini-m4
$s blast-radius --pulls 30
$s prometheus --out dora_pr.prom
$s weekly --host mac-mini-m4-pro --host mac-mini-m4 --html /var/lib/static-reports/dora-weekly.html [--blast-radius blast-radius.json]
```

`blast-radius` evaluates every profile at each merge commit, about 20 seconds per PR, so run it in the background.
`prometheus` writes node-exporter textfile metrics; [the dora-metrics collector](../../../modules/monitoring/dora-metrics/darwin.nix) runs it hourly on `mac-mini-m4-pro`.
The other four print JSON.

`weekly` buckets every metric by ISO week and says whether the latest complete week improved or got worse against the one before.
With `--html` it also writes a page with one chart per metric and that verdict.
Run it on `mac-mini-m4-pro` with the path above: the DORA Grafana dashboard links to `https://reports.mac-mini-m4-pro.internal/dora-weekly.html`.
`--blast-radius` takes the saved output of a `blast-radius` run and adds the blast radius series for the weeks it covers.

## Comparing against a baseline

Earlier runs are kept in [baselines/](baselines/), one directory per date.
Save a new run next to them with the same file names, then compare the two with `jq` before claiming a refactoring helped.
A change that does not move a sub-metric, or moves it without moving its DORA metric, did not help.
