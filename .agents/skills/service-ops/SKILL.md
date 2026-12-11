---
name: service-ops
description: Restart, inspect, and read logs of the launchd-managed services (docker-compose stacks and native daemons) defined in this dotfiles repo. Use when a service must be restarted or its status/logs checked, and to get the launchctl domain and label right on the first try.
---

# Service Ops

Every service in this repo is a nix-darwin launchd job. `launchd.daemons.<name>`
becomes label `org.nixos.<name>` in the **system** domain; `launchd.user.agents.<name>`
becomes the same label in the **gui/$(id -u)** domain. Getting the domain wrong is the
most common failure — `launchctl kickstart org.nixos.foo` (no domain) and
`launchctl bootout gui/$(id -u)/org.nixos.<daemon>` (wrong domain for a system daemon)
both fail.

## Enumerate services

Derive the list from the code — do not maintain one here:

```bash
grep -rho 'launchd\.daemons\.[a-z0-9-]*' modules --include='*.nix' | sort -u
grep -rho 'launchd\.user\.agents\.[a-zA-Z0-9-]*' modules --include='*.nix' | sort -u
```

## Restart

```bash
# system daemon (all *-compose stacks, caddy, atticd, dnsmasq, ...)
sudo -n launchctl kickstart -k system/org.nixos.<name>

# comin (label set by the comin module, not org.nixos.*)
# its log is /var/log/comin.log, also set by the upstream comin module
sudo -n launchctl kickstart -k system/com.github.nlewo.comin

# user agent (llm-server, mlx-server, opencode-web, ...)
launchctl kickstart -k gui/$(id -u)/org.nixos.<name>
```

`-k` kills the running instance first; without it a running job is left untouched.
sudoers lets `sudo -n launchctl` run without a password, and
[settings.json](../../../modules/claude/settings.json) allows it for these labels.
Run it yourself without asking and report the restart afterwards.
Hand the command to the user (herdr-tab-handoff skill) only if `sudo -n` fails
with "a password is required".

## Status

```bash
sudo -n launchctl print system/org.nixos.<name> | head -20   # state, PID, last exit code
docker ps --filter name=<service>                          # containers of a compose stack
```

Compose project names come from the `name:` field in the module's `compose.yaml`
(or default naming) — confirm with `docker ps` rather than guessing.

## Verify secret delivery

To check that a container received a sops secret unchanged, compare hashes by
secret name with the [secret-hash-check script](../../../modules/sops/secret-hash-check/secret-hash-check.sh):

```bash
sudo -n /run/current-system/sw/bin/secret-hash-check <sops-secret-name> <compose-project> <compose-service> <in-container-path>
```

It prints only `match` (exit 0) or `mismatch` (exit 1), never the secret or a
hash; exit 2 is an error (unknown secret name, no container, unreadable file).
Do not hash `/run/secrets/` paths yourself: the block-secret-screen-reads hook
rejects them, and reading them needs a sudo password.

## Logs

- launchd job output: `/var/log/<name>.log` (the `StandardOutPath` in the module's
  `options.nix` — check there when the name differs).
- Container logs: `docker logs --tail 100 <container>`.
- For deeper investigation (Prometheus/Loki queries, triage flow), switch to the
  `investigate-service` skill.

## Start script

A daemon with `script` runs it as a `/nix/store/<hash>-<name>-start` file named
in the third `ProgramArguments` element (a list, so `nix eval --raw` fails).

```bash
# built from this checkout (run `nix build --no-link .#darwinConfigurations.<profile>.system` first if the path is missing)
nix eval --json .#darwinConfigurations.<profile>.config.launchd.daemons.<name>.serviceConfig.ProgramArguments | jq -r '.[2]' | grep -o '/nix/store/[^ ]*'

# deployed on this host
grep -o '/nix/store/[^"<]*<name>-start' /Library/LaunchDaemons/org.nixos.<name>.plist
```

## Caveats

- A `*-compose` restart recreates containers; data in named volumes survives,
  bind mounts survive, anything else does not. If in doubt whether state is at
  risk, list the affected volumes and confirm with the user first.
- `darwin-rebuild switch` reloads only the launchd jobs whose definition
  changed; unchanged jobs keep running as-is. Check status before assuming a
  rebuild restarted anything.
- comin is left unloaded or on its old plist when the deploy that ships its
  deferred self-reload runs, or when `org.nixos.comin-reload` fails (see
  [comin design](../../../modules/comin/design.md)). Recover by running the
  [darwin-rebuild script](../darwin-rebuild/scripts/darwin-rebuild.sh) from a
  checkout of `origin/main`, which installs the new plist outside comin.
  If forgejo-runner then leaves runs "waiting", run
  `sudo -n launchctl kickstart -k system/org.nixos.forgejo-runner`.
