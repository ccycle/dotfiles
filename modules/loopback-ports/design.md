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

## Not covered

Host ports published only in `compose.yaml` files (Forgejo, GitLab, Immich, monitoring, Pocket ID) and Attic's `listen` string are not registered: registering them would restate a literal that lives in a non-Nix file.
Moving those ports into Nix and interpolating them into the compose files would bring them under the check.
