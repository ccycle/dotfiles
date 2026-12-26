---
name: branch-preview
description: Start, list, or stop a per-worktree tailnet preview of a service (e.g. Grafana) at https://<branch-slug>.<service>.<hostname>.internal. Use to preview a branch in the browser before merging.
---

# Branch Preview

Run from inside the worktree. Design and limits: [modules/branch-preview/design.md](../../../modules/branch-preview/design.md).

```bash
modules/branch-preview/scripts/branch-preview.sh up grafana   # prints the URL
modules/branch-preview/scripts/branch-preview.sh list
modules/branch-preview/scripts/branch-preview.sh down         # this worktree's previews
```

The URL answers on the tailnet only after the `services.branchPreview` vhost is deployed on the host (a `darwin-rebuild switch` or a comin deploy of merged main).
Before that, check the preview from the host with `curl -H "Host: <slug>.grafana.<hostname>.internal" http://127.0.0.1:$(cat modules/branch-preview/router-port)/`.

To screenshot a dashboard from the host, deployed vhost or not, use the router port as an HTTP proxy so the browser sends the preview's host name (`http://`, not the printed `https://`):

```bash
modules/monitoring/tests/e2e/node_modules/.bin/playwright screenshot \
  --proxy-server="http://127.0.0.1:$(cat modules/branch-preview/router-port)" \
  --viewport-size=1600,1200 --wait-for-timeout=15000 \
  "http://<slug>.grafana.<hostname>.internal/d/<dashboard-uid>?from=now-7d&to=now" <out.png>
```

If the Playwright binary is missing, run `npm ci` in `modules/monitoring/tests/e2e`.

Edits to dashboard JSON in the worktree appear without a restart (Grafana re-reads provisioned files every 10 seconds).
`down` also runs from [the cleanup teardown hook](../../cleanup-worktree/teardown).
