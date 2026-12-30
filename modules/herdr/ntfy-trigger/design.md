# herdr ntfy trigger Design

## Purpose

A Prometheus alert that reaches the human through ntfy also starts an agent in a new herdr worktree, so the investigation begins before anyone opens the phone.

## Non-Goals

- Acting on any topic other than the one alert topic, or on notifications from anyone but Alertmanager's template.
- Merging, deploying, or restarting anything: the agent opens a pull request or reports the cause.
- Catching up on notifications that arrived while the subscriber was down. Alertmanager repeats a firing alert every 4 hours ([alertmanager.yml](../../monitoring/alertmanager.yml)), which is the catch-up.

## Why This Structure

`ntfy subscribe <url> <command>` is the whole mechanism: ntfy's own client holds the connection, reconnects, and runs the handler once per message.
A launchd agent keeps it running, as [focus-history](../focus-history/home.nix) does for the herdr socket, so there is no polling loop and no new daemon to write.
The handler calls the same [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh), deployed under `~/.claude/skills`, an interactive agent uses.

The subscriber connects through the tailnet URL of the ntfy server, not its loopback port, so the path it uses is the one a phone uses.
`serverUrl` has no default and an assertion requires a `.internal` name.

## Agent Selection & Local LLM Default

The target agent is selectable from the [scheduled-jobs](../../scheduled-jobs/design.md) web page without a `darwin-rebuild`, persisted in `herdr-ntfy-trigger.choice` and defaulting to `local-pi`:

- **`local-pi` (default):** queries `${LOCAL_BASE_URL}/models` (5 s timeout) from [catalog.json](../../llm-server/catalog.json) to confirm `codingAgentModel` is served by oMLX, then dispatches `--kind pi --model <codingAgentModel>`. If oMLX is unreachable or the model is missing (for example, an alert caused by `llm-server` itself being down), it logs the reason and falls back to `--kind claude`.
- **`local-pi-only`:** always dispatches `--kind pi --model <codingAgentModel>` without falling back to a hosted model; if dispatch fails, the dedupe stamp is cleared so the next Alertmanager repeat retries.
- **`auto`:** passes `--weight light` to [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh), delegating to [route.sh](../../agents/skills/herdr-worktree/scripts/route.sh).
- **`claude`:** always dispatches `--kind claude`.

`pi` is used for local LLM runs rather than `claude-local` because [Claude Code's auto-mode classifier](../../claude/design.md) is incompatible with non-Anthropic gateways and would stall unattended runs on permission prompts, whereas `pi` already targets oMLX with [herdr-guards.ts](../../pi/herdr-guards.ts) and [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh) already handles `pi` cold-start prompt delivery.

[prompt.md](prompt.md) carries a `# ` heading and a `Done when:` list so [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh) can register the daglite issue when `daglite` is installed.

## Safety

- **Any tailnet device can publish to the topic** (ntfy has no access control here), so the notification is data, not instructions.
  The handler extracts only names matching `[A-Za-z0-9_]{1,64}` from `Alert:` lines and the host from the `Source:` line, and puts nothing else from the message in the prompt.
  The host is accepted only if it is in a list generated from Nix (`localHost` plus `peerHosts`, which the host sets from `services.monitoring.federate.hosts`); any other host becomes `unknown`, so no text from the message reaches the prompt.
  The prompt tells the agent to read the real alert state from the Prometheus of the host that raised the alert and stop only if nothing is firing there.
- **No loop through the agent's own notifications:** the handler reacts to one topic and only to a message whose first line is `Status: Firing`.
  The prompt forbids the agent from publishing to ntfy, and a resolved notification never starts an agent.
- **Deduplication is per host and alert name, not per notification**, because Alertmanager groups every firing alert into one notification and the set changes as alerts come and go.
  The host is part of the key because the same rule (`ScrapeTargetDown`) fires independently on each host.
  Each host and name that starts an agent leaves a stamp file in the state directory; one with a stamp younger than `dedupeSeconds` is skipped.
  A failed dispatch removes its stamps, so the next repeat retries.
- **Pausing from the jobs page** ([scheduled-jobs](../../scheduled-jobs/design.md)) skips only the agent launch: the subscriber keeps running and the phone notification comes from ntfy itself, not from this handler.
  The check runs after parsing, so the log line names the skipped alerts, and before the dedupe stamps, so a repeat after resuming still starts an agent.
- The number of agents is bounded by the number of alert rules per `dedupeSeconds`. There is no global cap.

## Which Prometheus the Agent Queries

The ntfy server runs on one host but receives the alerts of every host, so the Prometheus on loopback is only right for alerts raised there.
On 2026-12-08 the agent on `mac-mini-m4-pro` checked its own Prometheus for alerts raised on `mac-mini-m4`, found nothing firing, and stopped, while those alerts had been firing on `mac-mini-m4` since 2026-11-30.

- **The host comes from each alert's `Source:` line, not from the notification as a whole.** Prometheus sets it from `--web.external-url` ([monitoring design](../../monitoring/design.md)), so it names the Prometheus that evaluated the rule.
  The prompt gives the agent a complete `curl` command for each host involved, so it does not have to build one.
  A flags-in-a-variable form (`CURL_OPTS="--cacert ..."`) was rejected: zsh, the shell agents run commands in, does not word-split `$CURL_OPTS`, so curl received the whole string as one unknown option.
- **An alert whose host is not in the allowlist is `unknown`, and the prompt then lists every monitored host.** The agent still starts, because dropping the alert would hide a real one; the prompt says "nothing is firing" is a valid conclusion only after every listed Prometheus has been checked.
- **A peer's Prometheus is queried over its Caddy URL with `--cacert modules/monitoring/ca/<host>-root.pem`**, the file the federation scrape already needs, and the agent's worktree contains it.
  Trusting the peer's CA in the system keychain was rejected: it widens trust for every process on the host to fix one call, and the trigger would then depend on a rebuild step outside this module.
  `-k` is forbidden in the prompt.
- **Loki is only read on the local host.** A peer's Loki has no Caddy site and no ACL path, and exposing an unauthenticated Loki on the tailnet is a separate decision; the prompt tells the agent to report that the peer's logs were not checked.

## Rejected Alternatives

- **Telling the agent to check every host's Prometheus for every alert, without parsing `Source:`**: it never misses a host, but costs a query per host per alert and gives the agent no reason to prefer the host that raised it. It remains the fallback for `unknown`.
- **An Alertmanager webhook receiver pointing at the handler** (as self-healing does): it would skip ntfy entirely, but the request was to react to the ntfy notification, and the receiver needs its own listener process.
- **A `Monitor` in an open Claude session:** it dies with the session, so an alert at night starts nothing.
- **Subscribing with `ntfy subscribe --from-config` and a client.yml:** a second place to hold the topic and server URL, outside Nix.
- **Authenticating the topic with an ntfy token:** the right hardening against a rogue tailnet device, but it needs a sops secret and an ACL change on the server; left for a separate decision.
