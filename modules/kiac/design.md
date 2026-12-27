# kiac Design

## Purpose

Declare the "homelab" k3s cluster on apple/container and make its recovery after a host reboot observable without logging in to check by hand.

## Why This Structure

- **Recovery is a login-time one-shot agent (`kiac-resume`), not a KeepAlive daemon.**
  kiac and apple/container are per-user tools, and resuming a healthy cluster again in a loop would only add VM churn.
- **Health is observed by a separate periodic agent (`kiac-health`) that only reads.**
  It never remediates; a failed recovery shows up as Prometheus alerts in the `kiac` rule group of [modules/monitoring/prometheus-rules.yml](../monitoring/prometheus-rules.yml) and is fixed by a human.
- **All probes go through `container exec`**, which talks to Apple's runtime over XPC.
  Host binaries not signed by Apple (kubectl, kiac, nix-built tools) get EHOSTUNREACH to the 192.168.64.x vmnet under macOS Local Network privacy, so host-side kubectl or a Prometheus scrape of the node cannot work.
- **Signals are node_exporter textfile metrics**, reusing the monitoring stack's existing collector instead of a new exporter or scrape job.
  The `.prom` files persist across reboots, so "did recovery happen after this boot" is answered by comparing `kiac_resume_end_timestamp_seconds` with `node_boot_time_seconds`, not by the mere presence of a series.
- **Logs live in `/var/log`, not `~/Library/Logs`**, so they fall under the monitoring stack's host-log collection (`/var/log/*.log`) without a kiac-specific collector rule.

- **The installed apple/container is compared against the flake pin, never installed by activation.**
  The pin is a signed `.pkg` that needs `sudo installer`, which stays a manual step, so the version it installs can silently fall behind the pin.
  The expected version is read from the pinned package's own metadata, so bumping the flake input is the only edit and no second copy of the version exists.
  Both the resume agent (fails before touching the runtime, naming the install script) and the health agent (alertable, covers a running apiserver older than the CLI) check it.
- **Stale image snapshots are detected, and repaired only by hand.**
  apple/container records each snapshot's absolute path when it unpacks an image and copies from that path later, so moving the app root (a home directory rename) breaks new containers while running ones stay healthy.
  Repair rewrites the recorded path instead of deleting the snapshot for re-unpacking, which needs no download and touches no image.

## Non-Goals

- No automatic remediation: the self-healing daemon ignores these alerts (no compose project), on purpose.
- No Grafana dashboard: the alert rules plus one PromQL query answer the reboot question.

## Rejected Alternatives

- **Run the signed installer from darwin activation.** An unattended `sudo installer` on every switch was judged too risky.
- **Fail activation on version drift.** comin deploys the whole host; one stale runtime would block every unrelated change.
- **Obtain apple/container as a Nix store package** (nixpkgs `container`, a third-party flake, or a derivation over the existing pin).
  Extracting the signed payload into the store keeps the Developer ID signature valid and the virtualization entitlements on the runtime and network plugins, so signing is not the blocker.
  It is not chosen because running the apiserver from a store path on the versions in use is unproven here, and adopting it restarts the production runtime and re-registers its launchd services.
  Reopen it once a store-path runtime has been started on a host whose runtime is already down.
