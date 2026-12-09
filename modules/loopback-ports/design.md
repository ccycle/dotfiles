# loopback-ports

A per-host registry of the 127.0.0.1 ports services bind, so two services claiming one port fail evaluation instead of crash-looping after deploy.
PR #166 put the static-reports delete handler on 4181, which opencode-web's oauth2-proxy already held; nothing caught it until launchd showed `Address already in use`.

## Why a registry option, not a grep

Ports come from `let` bindings, option defaults, and host overrides (`services.t3code.port`).
Only the evaluated config knows the final value on a given host, and only for enabled services, so the check is a nix-darwin assertion over `networking.loopbackPorts`.
A literal grep would miss host overrides and flag ports of services that never run together.

## Shape

Keyed by owner, valued by port: the owner name is what the error message reports, and attribute-set merging already rejects two modules registering the same owner.
Each module registers next to where it defines the port, inside its `enable` guard.

## Unregistered ports fail evaluation

The registry only works if every port is in it: branch-preview picked 4185 because the scheduled-jobs oauth2-proxy never registered it, and Docker bound it anyway.
A second assertion scans the rendered `/etc/caddy/sites/*` and launchd scripts for `reverse_proxy`/`forward_auth` upstreams and `--<flag>=127.0.0.1:<port>` binds, and fails for any port no owner registered.
Compose-published services register their literal next to the caddy site that proxies to it, so a changed upstream fails until the registration follows.

## Not covered

Host ports published only in `compose.yaml` files and Attic's `listen` string are registered by hand, as a literal beside the caddy upstream; nothing ties the literal to the compose file.
A port a service binds without a `127.0.0.1:<port>` flag or caddy upstream (a bare argument such as the scheduled-jobs toggle handler) is seen only through its caddy site.
Moving those ports into Nix and interpolating them into the compose files would bring them fully under the check.
