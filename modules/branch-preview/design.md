# Branch Preview Design

## Purpose

An agent changes a service in a worktree; the user, working over SSH from another device, needs to open the result before it is merged.
Each worktree can run a preview of a service at `https://<branch-slug>.<service>.<hostname>.internal`, reachable on the tailnet.
Grafana is the first service. Adding another means one entry in [services.json](services.json) and one recipe in [scripts/recipes](scripts/recipes).

## Why the mechanism is service-agnostic

Everything except "how to start this service's container" is the same for every service: name resolution, TLS, auth, routing and cleanup.
Only that last step lives in a per-service recipe.
A recipe starts one container named `preview-<service>-<slug>` on the `branch-preview` Docker network; it may join other networks, as the Grafana recipe joins the monitoring stack's to reach the production datasources by their compose service names.

## Why the shape is a router container behind one wildcard vhost per service

The tailnet ACL only allows ports 80, 443, 53 and 22, and production Caddy owns `:443`, so previews must be vhosts on production Caddy (see [static-reports design](../static-reports/design.md)).
Caddy runs with `admin off`, so a vhost per branch would mean restarting the one process that fronts every service.
The routing therefore has to be data, not config.

Measured on this host, none of the stock-Caddy options worked:

- A port file per slug (`reverse_proxy 127.0.0.1:{file.<dir>/{slug}}`): Caddy does not expand a placeholder nested inside another placeholder.
- The container name as upstream (`preview-x.orb.local`): the name resolves, but a Caddy process started from this SSH session fails to dial it with "no route to host" (macOS Local Network privacy, see the vmnet note in memory). Whether a root launchd daemon is exempt was not measurable without deploying.
- A unix socket in a bind mount: the socket file appears on the host but connecting to it fails through OrbStack's virtiofs.

So one nginx container (`branch-preview-router`) publishes the single loopback port in [router-port](router-port) and resolves `preview-<service>-<slug>` through Docker's embedded DNS on every request.
A new preview becomes routable the moment its container exists; removing the container removes the route. No port allocation, no published port per preview, no Caddy reload.
The router starts on the first `up`, reloads its service-to-port map on every `up`, and is removed with the last preview.

## Why the wildcard is one label deep per service

Caddy and TLS wildcards cover only the leftmost label, so each service needs its own `*.<service>.<hostname>.internal` vhost.
Those are generated from `services.json`. The internal CA issues a wildcard certificate for each; this was checked with a scratch Caddy using the same site shape (wildcard certificate obtained, https origin, working WebSocket).
DNS needs nothing: dnsmasq already answers every name under `<hostname>.internal`.

## Why auth reuses the static-reports session

Previews would otherwise need their own Pocket ID client and secrets per host name.
Instead the wildcard vhosts `forward_auth` against the oauth2-proxy of [static-reports](../static-reports/darwin.nix), whose cookie is scoped to `.<hostname>.internal` and whose redirect whitelist covers the same domain.
The OIDC callback stays on `reports.<hostname>.internal`; the session cookie is valid on every preview host.

- Trade-off: the session cookie is now sent to every vhost under the host domain, and any Pocket ID user (static-reports sets no `allowedGroups`) can open previews. Production Grafana is limited to the `grafana_admins` group.
  Previews are therefore anonymous Viewer with the login form disabled, so nobody can obtain more than read access to dashboards through a preview.
- Rejected: a second oauth2-proxy with a wildcard callback URL (needs a new client, secrets and Pocket ID wildcard support), and exposing the container on a loopback port with anonymous access only (not reachable from the user's device).

## Why datasources are production's

The Grafana recipe mounts the worktree's unmodified `modules/monitoring/grafana/provisioning` and dashboards, and joins `monitoring_default`.
`prometheus`, `loki` and `tempo` then resolve exactly as in production, so the dashboards render against real data and no datasource definition is duplicated.
Queries are read-only. The isolated e2e stack of the monitoring tests starts empty and cannot show long-range panels, which is why it is not used here.

## Lifecycle

`up` and `down` are explicit, run from the worktree. There is no watcher.
[.agents/cleanup-worktree/teardown](../../.agents/cleanup-worktree/teardown) calls `down`, so removing a worktree removes its previews.

## Constraints

- Requires `services.staticReports.enable` on the host (asserted).
- A slug is the branch name lowercased with every non-alphanumeric run replaced by `-`, at most 50 characters. Two worktrees whose branches map to the same slug are refused.
