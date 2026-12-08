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

## Safety

- **Any tailnet device can publish to the topic** (ntfy has no access control here), so the notification is data, not instructions.
  The handler extracts only names matching `[A-Za-z0-9_]{1,64}` from `Alert:` lines and puts nothing else from the message in the prompt.
  The prompt tells the agent to read the real alert state from Prometheus first and stop if nothing is firing.
- **No loop through the agent's own notifications:** the handler reacts to one topic and only to a message whose first line is `Status: Firing`.
  The prompt forbids the agent from publishing to ntfy, and a resolved notification never starts an agent.
- **Deduplication is per alert name, not per notification**, because Alertmanager groups every firing alert into one notification and the set changes as alerts come and go.
  Each name that starts an agent leaves a stamp file in the state directory; a name with a stamp younger than `dedupeSeconds` is skipped.
  A failed dispatch removes its stamps, so the next repeat retries.
- The number of agents is bounded by the number of alert rules per `dedupeSeconds`. There is no global cap.

## Rejected Alternatives

- **An Alertmanager webhook receiver pointing at the handler** (as self-healing does): it would skip ntfy entirely, but the request was to react to the ntfy notification, and the receiver needs its own listener process.
- **A `Monitor` in an open Claude session:** it dies with the session, so an alert at night starts nothing.
- **Subscribing with `ntfy subscribe --from-config` and a client.yml:** a second place to hold the topic and server URL, outside Nix.
- **Authenticating the topic with an ntfy token:** the right hardening against a rogue tailnet device, but it needs a sops secret and an ACL change on the server; left for a separate decision.
