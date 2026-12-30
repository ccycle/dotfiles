# Scheduled Jobs Design

## Purpose

Let the user see every scheduled job on the host in one list and pause, resume, or adjust per-job allow-listed choices from a browser, without a darwin-rebuild.

## Non-Goals

- Running a job on demand, or showing its last result. The page only decides whether the next scheduled run does anything and which allow-listed option it reads.
- Monitoring probes (data-dir-size, thermal-pressure, dnsmasq-healthcheck, launchd-job-state, kiac-health). Pausing one only makes its metrics go stale and its alert fire, so they are not registered.

## Why This Structure

- A pause is a flag file per job, checked by a guard at the top of the job's script. The launchd job stays loaded, so `enable` options keep meaning "installed on this host" and the flag means "runs next time".
- Each owning module registers its job in `services.scheduledJobs.jobs` and puts the guard in its own script, the same way modules add `services.pocket-id.oidcClients` or portal entries. This module never edits another module's launchd definition, so a module that does not register stays untouched.
- The schedule shown on the page is read from the job's launchd definition rather than restated in the registration, and an assertion fails the build when a registered name has no scheduled launchd job.
- The page sits behind its own oauth2-proxy and Pocket ID client, the same gate as [static-reports](../static-reports/design.md), and registers a `Scheduled Jobs` entry in `services.caddy.portalEntries` (with [jobs-logo.svg](jobs-logo.svg) and `alwaysOn = true`) so it appears on the Caddy portal index and is probed by monitoring. Requests go to a stdlib-only loopback handler that only accepts names from the generated job list. `PUT` and `DELETE` change state; a cross-site page can send neither without a CORS preflight, and the handler never answers one, so no CSRF token is needed.
- A job started by an event instead of a schedule registers with `trigger`, a line shown where the schedule would be. The alert subscriber in [herdr ntfy-trigger](../herdr/ntfy-trigger/design.md) is one: the user pauses agent launches during a deliberate outage without unloading the subscriber. The assertion requires `trigger` exactly when the launchd job has no schedule, so a scheduled job cannot hide its real schedule behind a label.
- A job may also register an optional `choice` (a labeled allow-list of `^[a-z0-9-]+$` values plus a `default`, persisted atomically to `<flagDir>/<name>.choice` via `PUT /api/jobs/<name>/choice` with a JSON body). `toggle.py` rejects any value outside the generated allow-list and falls back to `default` if the file is missing or holds a removed value, keeping this module agnostic to what each owning script does with the choice.
- self-healing checks its flag inside the daemon script, not in the launchd wrapper, because the Alertmanager webhook starts the same script directly. The check runs after the heartbeat trap is set, so a paused daemon still writes its heartbeat and SelfHealingHeartbeatMissing stays quiet.

## Rejected Alternatives

- **`launchctl disable` / `bootout` instead of a flag file**: nix-darwin's activation runs `launchctl load -w` for every job whose plist changed, which clears the disabled state, so a pause would silently end at the next rebuild or comin deploy.
- **Wrapping every scheduled launchd job automatically**: rewriting other modules' launchd definitions from here would make every scheduled job pausable, including the monitoring probes, and couple this module to how each one builds its command.
- **Keeping the page under the todo-agent module**: it started there for one job, but a list of every job does not belong to any one of them.
- **Persisting raw agent flags or model IDs in the choice file**: storing allow-listed profile IDs (such as `local-pi`) instead of raw CLI arguments keeps the HTTP boundary fail-closed and lets [catalog.json](../llm-server/catalog.json) rotate the underlying local model without breaking saved state.
