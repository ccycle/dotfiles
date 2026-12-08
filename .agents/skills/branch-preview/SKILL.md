---
name: branch-preview
description: Start, list, or stop a per-worktree preview of a service (currently Grafana dashboards against production data) at https://<branch-slug>.<service>.<hostname>.internal, reachable from the user's own devices on the tailnet. Use when the user wants to look at a branch's change in the browser before it is merged.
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

Edits to dashboard JSON in the worktree appear without a restart (Grafana re-reads provisioned files every 10 seconds).
`down` also runs from [the cleanup teardown hook](../../cleanup-worktree/teardown).
