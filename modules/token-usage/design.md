# Token Usage Design

## Purpose

Give per-session visibility into the token use of every coding agent in use (Claude Code, opencode, pi, agy), show the fixed subscription fees actually paid, and expose each agent's remaining subscription quota so dispatch can route work to the agent that still has quota.
None of this depends on an agent's own dashboard or a third-party monitoring project.

## Why This Structure

- **Claude Code reports its own usage over OTLP, straight into Prometheus's OTLP receiver** (`/api/v1/otlp`), not through Alloy.
  Claude Code's OTel metrics label each sample with `query_source` (main or subagent) and `effort`, which the transcript-based aggregation dropped, and Prometheus can ingest OTLP itself, so a metrics pipeline in Alloy would add a hop with nothing to do.
  Prometheus needs cumulative temporality.
- **The OTel env reaches Claude Code through the Nix-built `--settings` file**, merged from `services.tokenUsage.claudeSettings` only on hosts that enable this module.
  The repo-wide [Claude settings](../claude/settings.json) is shared by every host, and only the monitoring host has a Prometheus to send to.
  A `--settings` file's `env` does enable the exporter (measured 2026-12-16 against a throwaway Prometheus).
- **Claude Code subscription quota comes from a statusLine script**, because the statusLine stdin JSON (`rate_limits`) is the only place Claude Code exposes it; OTel has no rate-limit metric.
  The script rewrites `claude_code_quota.prom` on every render, so the file is as fresh as the last interactive Claude session.
  It is exempt from `TextfileMetricStale`: days without Claude use are normal, and a stale value is harmless because consumers treat a window whose `resets_at` has passed as fully remaining.
- **agy quota is polled with `agy usage --json` from this LaunchAgent**, which now runs every 5 minutes instead of daily so routing decisions see a quota at most 5 minutes old.
  agy has no statusLine, and the call starts no session and spends no tokens.
- **opencode's "quota" is a recent provider rate limit read from its own database, written to a separate `opencode_quota.prom`.**
  The response headers of the 429s stored in the 1.x `message` table (2026-08) carry no `retry-after` or rate-limit field.
  opencode 2.x records each failed turn in `session_message` as an assistant row whose `error` is `{"type":"provider.error","message":"... Rate limit exceeded ..."}`, so a model with such a row within `OPENCODE_RATE_LIMIT_COOLDOWN_SECONDS` is reported limited (remaining 0) until that long after its latest one.
  The one-hour cooldown is a start value: the observed 2026-08-30 burst on `mimo-v2.5-free` lasted five minutes.
  The file holds only currently limited models, so no series means not limited, and it is written before `agy usage` runs so an agy failure cannot hide an opencode limit.
- **Every quota writer emits the same metric families** (`agent_quota_remaining_ratio`, `agent_quota_resets_at_seconds`, labels `agent`/`group`/`window`) and shares [one HELP/TYPE header](quota-header.prom): node_exporter merges a family across textfiles only when the help text matches.
  Claude's `used_percentage` is converted to a remaining fraction at write time so every consumer reads one direction.
- **Agents are unified at the Prometheus metric-name layer, not at ingestion.**
  Each agent is ingested by its cheapest path (OTLP for Claude Code, a textfile from `aggregate.py` for the rest), and the `agent-usage` recording rules in [the Prometheus rules](../monitoring/prometheus-rules.yml) map both to `agent:tokens`, `agent:subscription_usd_per_month` and `agent:quota_remaining_ratio` with common labels.
  Dashboards and routing read only the `agent:*` names, so changing how one agent is ingested touches one rule.
- **The Claude Code rules read `last_over_time(...[30d])`**, because OTLP-pushed series go stale five minutes after a session stops sending, while textfile gauges are re-scraped for 30 days.
  `last_over_time` gives a finished session the same 30-day lifetime as a textfile one.
  Its ceiling: a session resumed in a new Claude Code process restarts its counter under the same labels, so the rule then reports only the latest process; switch to a `sum` of per-process `increase` if resumed sessions turn out to matter.
- **Runs as a user LaunchAgent (`launchd.user.agents`), not a root
  daemon.** It only ever reads this user's own agent state (opencode's SQLite db, pi's and agy's session files, `agy usage`), and writes into a world-writable
  textfile dir - none of that needs root, unlike `modules/monitoring`'s
  node-exporter/textfile-collector daemons, which touch root-owned system
  paths.
- **pi usage is summed from its session JSONL** (`message.usage`, per session and model).
- **agy usage is summed from each conversation's `transcript.jsonl`**, keyed by the model id with its effort suffix (`-low` ... `-xhigh`) stripped, so `gemini-4-hydrogen-high` counts as `gemini-4-hydrogen`.
  agy's `input_tokens` excludes cache reads (in 2259 of 2435 steps measured on 2026-12-16, `cache_read_tokens` exceeded `input_tokens`), so the two are counted separately.
- **opencode usage is read from its own SQLite `session_v2` table** (the 1.x `session` table only until the database is migrated; 2.x leaves it behind, frozen), not its JSONL-equivalent, because opencode already stores `tokens_input`/`tokens_output`/etc. per session there (confirmed via `.schema session_v2` against a database written by opencode 2.6.7).
- **The only payment shown is the fixed monthly subscription fee**, a configured value (`services.tokenUsage.subscriptionUsdPerMonth`, required for `claude-code` and `agy`) that `aggregate.py` emits as `agent_subscription_usd_per_month`.
  No per-token cost is shown, because none of the available figures is a payment:
  Claude Code's own `claude_code_cost_usage_USD_total` is an estimate (its docs say so; one measured session was about 75% of the API list price computed from the same tokens);
  agy records no cost and is a flat subscription;
  opencode and pi report cost 0.0 for every session (local models and free tier), so there is no pay-per-token spend locally.
- **The fee is configured because no agent exposes it.**
  `claude auth status` reports the plan name (`subscriptionType`) but neither price nor billing cycle (monthly $20 versus annual $17 per month on claude.com/pricing), and `agy usage` returns only remaining fractions and reset times, with no plan or price.
- **Per-chat label cardinality is bounded by a 30-day active window**, not
  by any Prometheus-side relabeling. Both aggregators skip
  sessions/transcripts untouched in the last 30 days before they're even
  parsed (pi and agy: file mtime; opencode: `session_v2.time_updated`; Claude Code: the rules' 30-day range), so the
  number of distinct `session` label values in flight at any time roughly
  tracks Prometheus's own 30-day retention (`prometheus.yml`) instead of
  growing without bound as chat history accumulates.
- **Written straight into this host's node-exporter textfile dir, on the host that runs the monitoring stack.**
  node-exporter's `--collector.textfile.directory` only reads local files, and the sessions and the stack live on the same machine (`mac-mini-m4-pro`).
  The directory is `chmod 777` (see [modules/monitoring/options.nix](../monitoring/options.nix)) so this unprivileged agent can write into it, the same trust tradeoff already made for `$MONITORING_DATA_DIR` on a single-user, tailnet-only home server.

## Rejected Alternatives

- **Keeping the Claude Code JSONL aggregation next to OTel** - rejected; two sources for one agent would double-count unless every query picked one.
  Accepted cost: 30-day Claude Code panels under-report until OTel has 30 days of history.
- **opencode's `experimental.openTelemetry`** - rejected as a usage source; its config schema describes it as "OpenTelemetry spans for AI SDK calls", i.e. traces, not metrics, so the SQLite session table stays the source.

- **Pushing the `.prom` file over SSH (scp to `remoteHost`)** - the original design, removed on 2026-11-28.
  It never delivered a sample: the Nix `openssh` rejected the Apple-only `UseKeychain` line in `~/.ssh/config`, and this host has no `authorized_keys` for a same-host login anyway, while the script exited 0 so launchd showed success.
  Revisit only when a second machine with its own sessions needs to report; at that point make the remote target explicit and its auth tested.
- **A third-party opencode monitoring dashboard/exporter** - rejected;
  reading opencode's own SQLite session table directly is simpler than
  standing up another tool, and this repo already has direct-SQLite-read
  precedent ([modules/attic/attic-exporter.py](../attic/attic-exporter.py)).
- **Estimating cost from tokens (list prices, a price table, Zen free-tier approximations)** - rejected; every such figure is an estimate or conversion, not an amount paid.
- **Reading the fee from the agents or a price-page watcher** - rejected for now; see the fee bullet above for what the agents expose.
- **Unbounded historical retention of every chat's token series** -
  rejected; see the cardinality bullet above.
