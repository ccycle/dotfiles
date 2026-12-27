# Monitoring Design

## Purpose

Answer "which subsystem is failing" for the self-hosted service stacks
(GitLab, Immich, OpenCloud) without SSH-and-grep archaeology: metrics in
Prometheus, logs in Loki, dashboards in Grafana, and machine-queryable APIs
for agent-driven investigation.

## Non-Goals

- No vendored community dashboards. Only compact hand-written dashboard JSONs
  are checked in; large community dashboards (e.g. grafana.com ID 193 for
  Docker) can be imported manually through the UI into the persistent Grafana
  volume if wanted.

## Why This Structure

- **Cross-stack scraping goes through host-published loopback ports and the
  `host-gateway` extra_host**, not a shared docker network. The service
  stacks are independent launchd-managed compose projects; a shared network
  would couple their startup order and lifecycle. The cost is that every
  scraped service must publish its metrics port on the host's 127.0.0.1.
- **A service's scrape jobs live in `scrape/<service>.yml` and are mounted only on hosts that enable the service.**
  With one static `prometheus.yml`, a host without Forgejo or Attic still scraped them, so `ScrapeTargetDown` fired for as long as the host ran and a real outage looked like the usual noise.
  Prometheus's `scrape_config_files` keeps each fragment a plain YAML file; Nix only chooses which ones to copy into the mounted directory.
  Jobs every monitoring host has (Prometheus itself, the endpoint probe, node_exporter, Caddy, cAdvisor) stay in `prometheus.yml`.
- **GitLab is scraped with a minimal exporter set**, one signal per failure
  domain: Rails web metrics, sidekiq job execution, sidekiq queue backlog
  (only available from gitlab_exporter), postgres, redis. The bundled
  in-container node_exporter is disabled (cAdvisor already covers container
  resources; it would measure the Docker VM), and the bundled Prometheus and
  Alertmanager are disabled because this stack's Prometheus scrapes directly.
- **GitLab file logs are collected in addition to container stdout** because
  GitLab Omnibus writes its real logs (rails, sidekiq, gitaly, ...) to its
  log directory, not stdout. They are labeled with the same `compose_project`
  value as the container so one selector covers both.
- **Log lines get a normalized `level` label** extracted from JSON logs at
  collection time, so error filtering is a cheap label match rather than a
  full-text scan. `level` is bounded (safe cardinality); no other extracted
  field may be promoted to a label without considering cardinality.
- **Grafana is the human interface only.** Agent-driven investigation targets
  the Prometheus and Loki HTTP APIs directly (localhost, no auth); the
  `investigate-service` skill documents that contract. This is why datasource
  UIDs are pinned: dashboard JSONs and queries must be stable references.
- **Immich is instrumented the same way as GitLab**, one signal per failure
  domain: the app itself already exposes API/job telemetry
  (`IMMICH_TELEMETRY_INCLUDE=all`), so only the two dependencies it doesn't
  control — its bundled Postgres and Redis, neither of which ships an
  exporter — get sidecar `postgres_exporter`/`redis_exporter` containers.
  Immich's job-queue metrics only expose in-flight active count, not queued
  backlog, so there is no backlog alert for it (unlike GitLab's Sidekiq,
  which has a real backlog metric via `gitlab_exporter`).
- **OpenCloud is scraped from its debug port** (`PROXY_DEBUG_ADDR`), not
  port 9200 — oCIS/OpenCloud exposes Prometheus metrics on a separate debug
  HTTP server, not the app port. `opencloud-health.json` uses the
  `opencloud_proxy_*` and `reva_upload/download_active` metrics confirmed
  live post-deploy; `opencloud_proxy_requests_total` has no `status` label
  (unlike GitLab/Immich's HTTP metrics), so the error panel uses the
  dedicated `opencloud_proxy_errors_total` counter instead of a status-code
  breakdown.
- **Grafana's SQLite database lives on a Docker named volume, not the host
  bind mount Prometheus and Loki use.** Same underlying issue as
  [modules/pocket-id/design.md](../pocket-id/design.md) and [modules/forgejo/design.md](../forgejo/design.md): SQLite
  crashes with `SQLITE_BUSY`/`SQLITE_IOERR_SHMLOCK` on OrbStack's virtiofs
  host bind mounts as soon as a second process opens the live DB, and a
  named volume avoids this by living on VM-internal storage. Unlike
  Forgejo's split mount, this is a full swap of the whole Grafana data
  directory — it's small (SQLite DB, plugins, a few cache dirs) and none of
  it needs to stay host-visible, unlike Forgejo's git repositories.
  Prometheus's TSDB and Loki's tsdb index are not SQLite and are
  unaffected, so they keep their host binds. Grafana's image always runs as
  a fixed non-root user and never chowns its own data directory (unlike
  Forgejo/Pocket ID, which run as root initially and self-chown); this
  works anyway because Docker seeds a freshly created named volume from the
  image's own baked-in directory ownership — verified empirically before
  relying on it.
- **Forgejo is scraped from its own web port** (`host-gateway:3000/metrics`),
  enabled with `FORGEJO__metrics__ENABLED`. Forgejo (Gitea fork) exposes only
  `gitea_*` instance statistics (repositories, users, issues open/closed,
  labels, ...) plus Go/process runtime — verified live on 11.x it has **no
  HTTP traffic/latency/error metrics**, so `forgejo-health.json` has no
  request panels and no HTTP-error alert; availability/restart are the
  generic `ScrapeTargetDown`/`ContainerRestarting` rules and the one distinct
  alert is file-descriptor pressure. `gitea_issues_by_label` /
  `gitea_issues_by_repository` only emit once issues exist (the collector
  skips empty maps), so their dashboard panels are empty on a fresh instance.
  Forgejo uses its embedded SQLite, so — unlike GitLab/Immich — there is no
  separate datastore exporter. Logs flow to Loki through the generic docker
  discovery with `compose_project=forgejo` (stdout, not file logs, so no
  Alloy change was needed unlike GitLab).
- **Caddy access logs and metrics are configured globally, not per service
  module.** Following the same rationale as Tailscale's `default_bind` (see
  [modules/tailscale/design.md](../tailscale/design.md)), one global directive applies uniformly to
  every proxied vhost without coupling each service module to logging or
  metrics config.
- **Caddy access logs never record the query string**, not even with
  selective masking. Every SSO-capable service in this stack sends OIDC
  authorization codes and state values through query parameters on
  Caddy-fronted URLs, so any query-string capture is a token-leak risk into
  the audit log itself; recording only path, status, duration, and vhost
  removes the risk categorically instead of relying on a parameter denylist.
- **Caddy access logs are written to the same host log-file convention
  already scraped by the log collector for other host-native output**, so no
  collector-side config change is required to pick them up — mirroring how
  Forgejo's logs needed no collector change (already covered by the generic
  per-container discovery) while GitLab's did (its real logs bypass that
  path entirely).
- **`vhost` is the only Caddy access-log field promoted to a Loki label.** It
  is bounded by the small, fixed set of proxied services. Client IP and path
  stay in the unindexed log body, following the same cardinality discipline
  already applied to the `level` label.
- **Caddy metrics are scraped the same way every other service in this stack
  already is** — a metrics endpoint on a host loopback port, added as one
  more Prometheus scrape job. Caddy already runs natively on the host rather
  than inside a compose stack, so this is the direct host-native equivalent
  of the container-published-port pattern used everywhere else.
- **Host-level (macOS) metrics come from node_exporter run as a native
  launchd daemon, not a container.** A Linux container via OrbStack would
  only observe the container/VM's own filesystem, not the true host APFS
  volumes, so `node_filesystem_*` would be wrong. The daemon binds
  loopback-only (`127.0.0.1:9100`, same as every other scraped metrics port)
  and is picked up by the same `host-gateway` scrape pattern as Caddy below.
  This is how the _filesystem_ of the host itself (e.g. whether
  `/var/lib/static-reports` is accumulating) becomes answerable, which
  container-level cAdvisor metrics cannot show.

- **Host alerts watch only the volumes that hold data**: the Data volume, `/nix`, and the external `WD_BLACK_*` and Time Machine volumes.
  The other APFS volumes (Preboot, VM, Recovery, ...) are system-managed and run near full by design, so alerting on them would be noise.
- **Host memory "in use" is wired + active + compressed**, macOS's own notion of memory that cannot be reclaimed immediately.
  Inactive and purgeable pages are left out because macOS reclaims them on demand.

- **Native services are watched through launchd's own job table, for exactly the jobs this repo defines.**
  The job list is generated from `launchd.daemons` and `launchd.user.agents`, so a job that should exist but is not loaded is visible, which neither `up` nor cAdvisor can show (comin unloading itself mid-activation is one such case).
  A KeepAlive job's last exit status belongs to its previous process, so it alerts only on having no process; every other job alerts on a non-zero last exit status.
- **Alertmanager runs inside this same compose stack**, wired to Prometheus
  via `alerting.alertmanagers` in `prometheus.yml`, with no host port
  published — Prometheus reaches it over the compose network
  (`alertmanager:9093`) the same way Alloy reaches Loki/Tempo. Its one
  webhook receiver targets `host-gateway:9096`, the loopback port
  `modules/llm-server/self-healing`'s webhook listener binds — a native
  host process, not a stack container, following the same
  host-gateway pattern already used for Caddy/node-exporter scraping.
- **Tempo runs inside this same compose stack**, not a separate stack, and
  Alloy is the one OTLP ingestion point for traces (`otelcol.receiver.otlp`
  forwarding to `otelcol.exporter.otlp` → Tempo), mirroring the role Alloy
  already plays for logs. This keeps "one collector, one place" true for
  both signals and reuses the existing launchd/compose lifecycle rather than
  standing up a second stack with its own startup ordering. Scope is
  intentionally narrow for now: only the receiving pipeline exists (Alloy →
  Tempo → Grafana datasource), confirmed working with a manually-sent test
  span. No service sends real traces yet. Caddy is the intended first trace
  source, but whether the Caddy build in use has usable OTel tracing support
  is unverified as of this writing (same caution as the Caddy metrics-module
  constraint below) — wiring it in is a deliberate later decision, not an
  oversight.
- **comin alerts are built from comin's own exporter gauges only.**
  On 2026-11-23 every activation on `mac-mini-m4-pro` failed for about 19 hours while `comin_last_deployment_failed` stayed at 1, so the signal already existed and only the rule was missing.
  "Behind main" is inferred from the causes that keep comin from deploying a new commit (every remote failing, suspended, or the fetch loop stalled), not measured as a commit gap, because comin exports the deployed commit but not the fetched one.
  A crashed comin is left to `ScrapeTargetDown`.
  Like every rule here, these alerts also reach a human through ntfy (below).
- **Every `services.caddy.portalEntries` URL is probed, and that list is the only probe configuration.**
  Smoke-test skills only run when someone runs them, and scrape jobs only see services that export metrics: on 2026-11-29 immich, opencloud, and pocket-id on `mac-mini-m4` had answered 502 or nothing for about a week, and navidrome, pocket-id, dnsmasq, static-reports, and llm-server were not scraped at all.
  Portal entries already exist per enabled service per host, so a service gets a health check by being on the portal, with no per-service probe code; this is the shared health-check design that one-off per-service probes were deferred for.
  `alwaysOn` has no default so that every service states whether it may legitimately be down; a service started on demand would otherwise alert whenever it is dormant.
  The blackbox exporter runs natively on the host, like node_exporter.
  Redirects are not followed, so a down Pocket ID raises one alert for `auth.*` instead of one for every service behind it.
  Any status below 500 that proves the backend answered counts as reachable: on 2026-11-29 every healthy `mac-mini-m4-pro` endpoint answered an anonymous probe with 200 or, behind oauth2-proxy, 302.
  Probing another host is out of scope here: the native exporter does not trust the peer host's Caddy CA (on 2026-11-29: `x509: "Caddy Local Authority - mac-mini-m4 - ECC Intermediate" certificate is not trusted`).
- **Each host is watched from the other host, by federating the peer's Prometheus.**
  A host whose own deploy is broken also runs a broken monitoring config, so it cannot report itself: from 2026-11-21 `mac-mini-m4` ran a generation whose Prometheus still scraped GitLab and had no comin job and no endpoint probe, while immich, opencloud, and auth answered 502 or nothing, and nothing fired.
  `services.monitoring.federate.hosts` lists the peers, and each peer's public Caddy root certificate is committed as `ca/<host>-root.pem` (the hierarchy check keeps host modules from referencing monitoring files).
  Federated series keep the peer's `job` and `instance` and gain a `peer` label, so `CominDeploymentFailed`, `CominBehindMain`, `EndpointDown`, `ResticTaskFailed`, `ResticPruneStale`, and `ScrapeTargetDown` (on the federate job itself) each fire once per host, told apart by `peer`, with no second copy of the rules.
  Only absence needs its own rule: `PeerCominMissing` fires while the federate scrape succeeds but returns no comin series, which is what the 2026-11-21 generation looked like from outside.
  The peer's `up` is not federated: its `job` names (`immich-api`, ...) would reach the self-healing daemon, which maps jobs to local compose projects and could restart a healthy local stack for a remote failure.
- **TLS failures get their own alert, inferred from the probes, because the blackbox exporter exports no failure reason.**
  On 2026-11-29 Caddy started without the new ntfy site and answered `ntfy.*` with `tls: internal error`; `EndpointDown` fired after 5 minutes, but its text did not say that Caddy was the layer to fix.
  A handshake failure, an untrusted certificate, and a refused connection all leave `probe_http_status_code` at 0 with no reason metric (measured on 2026-11-29), so `EndpointTLSFailed` counts a probe as a TLS failure when it got no HTTP response while another probed site answered, which shows that Caddy itself is listening.
  The reason itself is only in the exporter's log line, so the Endpoints dashboard reads it from Loki instead of adding a second probe module per endpoint.
  `probe_success` stays 1 until a certificate actually expires, so `EndpointCertExpiringSoon` watches `probe_ssl_earliest_cert_expiry`; a value under 30 days means Caddy has failed to renew for a month.

- **Every alert reaches a human through one self-hosted ntfy on `mac-mini-m4-pro`, and still wakes self-healing.**
  The earlier "no alert notifications" non-goal assumed someone would look at Grafana; on 2026-11-29 `mac-mini-m4` had ten alerts firing for seven to seventeen days that nobody saw.
  Alertmanager sends each alert to both receivers (`continue: true`), so adding a human does not change what self-healing receives.
  Both hosts post to the same ntfy over HTTPS, so the iPhone subscribes to one server; `mac-mini-m4`'s Alertmanager reaches it on port 443, which the tailnet ACL already allows between servers.
  A container does not trust a peer host's Caddy CA, and the ntfy host may be a peer, so its public root certificate is committed under `ca/` and mounted in; `services.monitoring.notify.ntfyHost` picks both the URL and that certificate.
  ntfy forwards a poll request with each message ID to ntfy.sh (`--upstream-base-url`), because without it iPhone delivery can lag by hours; the alert text itself stays on the tailnet.
  `ntfyHost` has no default, so a host cannot enable monitoring without deciding where its alerts go.
  Every URL a notification carries is a tailnet URL: Prometheus runs with `--web.external-url` set to `https://prometheus.<host>.internal`, because without it the `Source:` line of the ntfy template held `http://<container id>:9090/graph?...` (measured on 2026-12-08), which no phone can open, and the notification's `click` action opens the Prometheus alerts page at the same host.
  The topic is `services.monitoring.notify.topic`, with no default, because the [herdr ntfy trigger](../herdr/ntfy-trigger/design.md) subscribes to the same one.
  Limitation: an alert about ntfy, or about Caddy on the ntfy host, cannot reach a human.
  On 2026-11-29 `EndpointDown` for `ntfy.*` fired at 10:41, and Alertmanager's posts to ntfy failed with the same `tls: internal error` until Caddy was restarted at 10:44; the phone app fetches messages through that same Caddy site, so posting to ntfy on its loopback port would not have helped either.
  No second channel exists that stays on the tailnet: posting the alert to ntfy.sh or email would send its text off the tailnet. Until one is chosen, Grafana's Endpoints dashboard and the firing alerts in Prometheus are the only places this failure shows.

- **Prometheus keeps 365 days, so DORA trends compare months and quarters.**
  30 days could not show whether a change helped over a longer horizon.
  On 2026-12-20 the TSDB held 4.7 GB for 30 days on `mac-mini-m4-pro` and 2.1 GB on `mac-mini-m4`, about 57 GB and 26 GB a year, against 3.5 TB and 4.0 TB free on the monitoring volumes.

- **Dashboards that read federated series pick a host, never sum across hosts.**
  A federated series differs from the local one only by `peer`, so an unfiltered `count` or `sum` silently merges both hosts (the DORA dashboard counted 42 local and 37 peer deployments as 42).
  The DORA dashboard's `$peer` variable matches this host with the empty regex `()`, since local series have no `peer` label.

- **PR-based DORA metrics come from a textfile collector on the Forgejo host ([dora-metrics/darwin.nix](dora-metrics/darwin.nix)).**
  Lead time, rework rate and the fix-follows-change failure rate exist only in git and Forgejo; the [dora-metrics skill](../../.agents/skills/dora-metrics/design.md) already measures them, so the collector runs its script hourly instead of keeping a second implementation.
  It keeps its own blob-less bare clone, because comin's checkout under `/var/lib/comin/repository` had refs pointing at missing objects on 2026-12-20.
  Per-PR gauges (`pr` label) carry merge timestamp, lead time, its stages (`stage` label), rework flag, and change-failure flag (non-rework PRs only) for merges within the 365-day retention window, so Grafana aggregates any `$__range` directly from the first run instead of precomputing fixed windows or waiting for counter history; keeping `rework` and `failed_change` as gauge values rather than labels avoids series churn when a later fix flips a PR to failed.
- **Container health alerts on a long hold, not on the first failed check.**
  cAdvisor reports `starting` and `unhealthy` as the same value, so the hold has to outlast a normal start.
  In the 30 days before 2026-12-27, engine and stack restarts cleared within 9 minutes, while real stalls lasted 30 minutes or more.

## Performance SLI Rules

- **Every SLI alert needs a traffic or volume floor next to its ratio.**
  `CaddyHigh5xxRatio` requires 0.05 requests/s (about 15 per 5 minutes) and `CominChangeFailureRateHigh` requires 10 deploys in 7 days, so one failed request on an idle vhost or two failures out of three deploys do not alert.
- **Latency is judged against its own history, not a fixed target.**
  Vhosts here range from static pages to Immich uploads, so one absolute p95 target would be wrong for most of them.
  `CaddyLatencyRegression` fires when a vhost's 30-minute p95 exceeds twice its 7-day median; a 250ms floor keeps a fast vhost going from 20ms to 40ms quiet.
- **Sustained-pressure thresholds sit above the measured baseline and below the spike alerts.**
  Over the 7 days to 2026-12-11, memory in use peaked at a 0.51 six-hour average and thermal pressure never left Nominal, so `HostMemoryPressureSustained` (0.8 over 6h) and `HostThermalPressureSustained` (Moderate over 6h) mark a shift in steady state that the 0.9/Heavy spike alerts miss.
- **The kernel CPU threshold counts cores, between the normal load and the episodes it exists for.**
  On `mac-mini-m4-pro`, system CPU is normally 0.3 to 0.5 cores; in two episodes ending 2026-12-26 and 2026-12-27 it stayed at 4.1 to 4.5 cores for hours, which surfaced only as scrape and CLI timeouts.
  A busy-ratio alert cannot see this, because it is under half the host.
- **Attribution is a periodic `ps` snapshot in a log file, not a per-process exporter.**
  The consumer of those episodes could not be identified afterwards: node_exporter is host-wide, cAdvisor sees only containers, and no `cpu_resource.diag` was written.
  A process exporter would add a collector and one series per process to Prometheus's 365 days of retention to answer a question that is asked only after an alert.
  Run as a non-root user, `ps` did not list `kernel_task` (checked 2026-12-27), so a snapshot with no process near the load does not clear the kernel itself.
- **The change-failure threshold comes from the DORA weekly rates.**
  Measured weekly rates were 10.6%, 4.8% and 61.5%; 30% separates the bad week from normal ones.
- **Caddy SLIs read Caddy's Prometheus histograms, not the Loki access log behind the Caddy RED dashboard.**
  The rule tests here run `promtool`, which cannot evaluate LogQL, and recording LogQL results into Prometheus would add a Loki ruler and a Prometheus remote-write receiver.

## Rejected Alternatives

- **Opening the peer's Prometheus port (9090) or the exporter ports on the tailnet** for cross-host scraping - rejected: the ACL allows server-to-server traffic only on 80, 443, and 53, and that isolation is kept on purpose.
  `/federate` through the peer's Caddy on 443 needs no ACL change, only the peer's CA.
- **Probing the peer's endpoints from this host's blackbox exporter** instead of federating the peer's own probes - rejected for now: the native exporter would have to trust every peer CA, and a peer stuck before the endpoint probe existed is already caught by `PeerCominMissing`.
- **A Celsius CPU temperature from macmon** (sudoless, nixpkgs `macmon` 0.6.1) - rejected after sampling it on `mac-mini-m4-pro` on 2026-11-28: five 1-second samples read 41.8, 28.7, 10.4, 28.7, 28.6 degrees C and `cpu_power` stayed 0.0.
  A 10 degree die is impossible, so the value cannot drive an alert; `thermal_pressure_level` stays the thermal signal.
- **Shared docker network between stacks** for scraping — rejected to keep
  stack lifecycles independent (see above).
- **Grafana MCP server** as the agent interface — rejected for now: the APIs
  are local and unauthenticated, so plain HTTP + a skill achieves the same
  with no service-account token to manage.
- **`prometheus_monitoring['enable'] = false`** as the way to disable
  GitLab's bundled Prometheus — rejected because it disables all bundled
  exporters too; the server and Alertmanager are disabled individually.
- **A textfile exporter comparing the remote `main` head with the deployed commit** for comin — rejected for now: it needs its own polling and remote access, and `CominDeploymentFailed` alone would have caught the 2026-11-23 incident.
  Revisit if comin falls behind without any of those causes showing.
- **Loki ruler for log-based alerts** — rejected while there is no
  notification channel; Prometheus alert rules cover the triage-entry-point
  need.
- **Tempo as a separate compose stack** — rejected for the same reason as
  the rejected shared-docker-network idea above: it would introduce a
  second independently-lifecycled stack for no benefit, when Alloy already
  gives this stack a single ingestion point pattern traces can reuse.
- **Full OpenTelemetry migration** (metrics/logs also going through OTLP,
  replacing Prometheus's pull scraping and the existing Loki log pipeline)
  — rejected; this round is traces only, additive to the existing
  Prometheus/Loki setup, not a replacement.
- **Instrumenting Caddy itself in this round** — rejected until the
  receiving pipeline (Alloy OTLP receiver → Tempo) is confirmed working;
  see the Tempo bullet above.
- **Selective masking of known-sensitive query parameters** (e.g. redacting
  only `code`/`state`) instead of dropping the Caddy access-log query string
  outright — rejected because it requires a denylist kept in sync with every
  OIDC-fronted service added in the future; a missed parameter would leak a
  token into the audit log. Dropping the query string entirely removes the
  maintenance burden and the failure mode at the same time.

## Constraints

- Containers trust the host's own Caddy root and no other host's.
  OrbStack copies the System keychain's trusted CAs into each container's `/etc/ssl/certs/ca-certificates.crt` when it starts, and the host's own Caddy root is in that keychain; a peer's root is not, so a container that calls a peer over HTTPS needs that peer's root committed under `ca/` and mounted in.
  Measured on `mac-mini-m4-pro` on 2026-12-11: Grafana's OAuth token exchange with Pocket ID and an Alertmanager webhook both verified the local Caddy with the image's default roots, while an Alertmanager given only `mac-mini-m4`'s root failed with `x509: certificate signed by unknown authority`.
- Host bind-mount sources must be macOS-canonical paths (`/private/var/log`, not `/var/log`).
  OrbStack resolves a `/var/...` source to its own Linux VM, so a `/var/log` mount silently shows the VM's logs instead of the host's.
- Root launchd daemons cannot read the external `/Volumes/WD_BLACK_*` volumes: macOS privacy protection (TCC) answers `Operation not permitted`, even for root.
  `data-dir-size` therefore runs `du` for a dataDir under `/Volumes` in an OrbStack container with the dir bind-mounted read-only, and keeps host `du` for the rest, because OrbStack resolves a `/var/...` mount source to its own VM.
  A target whose `du` fails is omitted instead of reported as a partial or zero size.
  On a host with no `data-dir-size` target, `node-exporter` deletes the file that daemon last wrote, because removing a daemon leaves its output to age into `TextfileMetricStale`.
- Host log files are tailed from their end when Alloy has no saved position for them, so a newly visible file contributes only lines written after that point, not its whole backlog.
- Every port published by a service stack must be unique across all stacks,
  because they all land on the host's 127.0.0.1. Check existing mappings
  before adding one; remap the container port when it collides.
- The Rails metrics endpoint is IP-whitelisted inside GitLab, and the
  effective client IP depends on the Docker runtime's NAT; the whitelist
  must stay broad enough to cover the runtime's bridge range.
- Compose files are static; anything host-dependent (hostname-derived URLs,
  storage paths) must flow in as environment variables exported by the
  launchd script.
- Caddy 2.11.7 emits per-request HTTP metrics only with the global `metrics { per_host }` option; without it `/metrics` serves only config and upstream gauges (measured 2026-12-11).
  Requests for a host that no site declares, including Prometheus's own scrapes of the metrics listener, carry `host="_other"`, which the SLI rules exclude.
- Caddy's metrics port is subject to the same cross-stack port-uniqueness
  constraint as every other scraped target.
