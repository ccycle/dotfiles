# Docker Runtime Design

## Purpose

Provide the Docker engine that the compose service stacks, their monitoring and their backups run on.
OrbStack is that engine today.

## Direction

The Mac server is meant to converge on apple/container.
If OrbStack is retired, the replacement is one Docker engine inside a single apple/container VM that keeps the compose files and the Docker API.
The migration is not started: the CPU it would save is unproven, it needs much more resident memory, and the items under Migration Blockers are open.

## Kubernetes

OrbStack's Kubernetes stays off: nothing runs on it, and its idle control plane cost about a tenth of a core.
The one testbed that needs it starts it on demand.

## Migration Blockers

Each was observed on the Mac mini with apple/container 1.4.1 and has to be solved or re-measured before any stack moves.

- A bind mount of an external volume raises a macOS "Removable Volumes" consent prompt for the container runtime and blocks until someone answers it on the screen.
- A port bound to loopback inside the VM is unreachable from the host, and every stack binds its ports that way.
- File events for changes made on the host do not reach the guest. OpenCloud and the Immich external library watch files.
- Host services that listen only on loopback are unreachable from the VM unless an administrator creates a localhost DNS redirect.
- Containers do not receive the host's trusted CA certificates, which OrbStack injects and Grafana's OIDC login relies on.
- The Docker engine starts only with apple/container's experimental options that leave kernel paths writable and unmasked.
- Memory the VM has touched is not returned to the host.

## Rejected Alternatives

- One apple/container VM per container: it has no compose, no Docker API for log and metric collection, no restart policy or health check, and each idle VM holds its own memory.
- Running the stacks in the k3s cluster: the idle control plane alone costs more CPU than the idle Docker engine VM carrying all stacks, and every stack and its tooling would have to be rewritten.

## Unenforced Constraints

- Starting or stopping OrbStack's Kubernetes restarts the Docker engine and therefore every production container. No check can see a manual `orb` command, so treat both, and a change of the setting while the cluster runs, as a planned outage.
