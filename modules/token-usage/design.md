# Token Usage Design

## Purpose

Give per-session visibility into the token spend of every coding agent in use (Claude Code, opencode, pi, agy), with an approximate USD cost, and expose each agent's remaining subscription quota so dispatch can route work to the agent that still has quota.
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
- **Both quota writers emit the same metric families** (`agent_quota_remaining_ratio`, `agent_quota_resets_at_seconds`, labels `agent`/`group`/`window`) and share [one HELP/TYPE header](quota-header.prom): node_exporter merges a family across textfiles only when the help text matches.
  Claude's `used_percentage` is converted to a remaining fraction at write time so every consumer reads one direction.
- **Agents are unified at the Prometheus metric-name layer, not at ingestion.**
  Each agent is ingested by its cheapest path (OTLP for Claude Code, a textfile from `aggregate.py` for the rest), and the `agent-usage` recording rules in [the Prometheus rules](../monitoring/prometheus-rules.yml) map both to `agent:tokens`, `agent:cost_usd` and `agent:quota_remaining_ratio` with common labels.
  Dashboards and routing read only the `agent:*` names, so changing how one agent is ingested touches one rule.
- **The Claude Code rules read `last_over_time(...[30d])`**, because OTLP-pushed series go stale five minutes after a session stops sending, while textfile gauges are re-scraped for 30 days.
  `last_over_time` gives a finished session the same 30-day lifetime as a textfile one.
  Its ceiling: a session resumed in a new Claude Code process restarts its counter under the same labels, so the rule then reports only the latest process; switch to a `sum` of per-process `increase` if resumed sessions turn out to matter.
- **Runs as a user LaunchAgent (`launchd.user.agents`), not a root
  daemon.** It only ever reads this user's own agent state (opencode's SQLite db, pi's and agy's session files, `agy usage`), and writes into a world-writable
  textfile dir - none of that needs root, unlike `modules/monitoring`'s
  node-exporter/textfile-collector daemons, which touch root-owned system
  paths.
- **pi usage is summed from its session JSONL** (`message.usage`, per session and model), and its own `usage.cost.total` is used as real spend when non-zero, the same way opencode's `session.cost` is.
- **agy usage is summed from each conversation's `transcript.jsonl`**, keyed by the model id with its effort suffix (`-low` ... `-xhigh`) stripped, so `gemini-4-hydrogen-high` prices as `gemini-4-hydrogen`.
  agy's `input_tokens` excludes cache reads (in 2259 of 2435 steps measured on 2026-12-16, `cache_read_tokens` exceeded `input_tokens`), so the two are priced separately.
  agy records no cost and is billed by subscription, so its cost is computed from list prices and labeled `approx="true"`.
- **opencode usage is read from its own SQLite `session` table**, not its
  JSONL-equivalent, because opencode already computes and stores
  `cost`/`tokens_input`/`tokens_output`/etc. per session there (confirmed
  via `.schema session` against a real `opencode.db`). Real spend
  (`session.cost`) is used as-is; recomputing it from raw tokens would just
  reinvent what opencode already gets right.
- **opencode Zen free-tier sessions get a second, `approx="true"` cost
  series** rather than being left at the real $0. Their `model` JSON
  (`providerID: "opencode"`, id suffix `-free`) has real cost 0 by design,
  but the raw token volume is still meaningful to see priced at a
  rough real-world equivalent. Self-hosted local-inference sessions
  (`ollama`/`llamaswap`/`mtplx`/`mlx-server` providers; `llamaswap` and the others were confirmed present in the same
  table) are left uncosted entirely - they run on the user's own hardware,
  so no market price applies, and pricing them would misrepresent local
  compute as a cloud spend.
- **The Zen free-tier price table is explicitly approximate**, not sourced
  from a live price list (there is no published price for a $0 free tier).
  `prices.json` documents this in its own `_comment` field so the ambiguity
  travels with the data, not just this doc.
- **`prices.json` prices only what agy runs** (Gemini and the Claude models agy offers) plus the Zen free-tier approximations; Claude Code reports its own cost over OTel.
  The Anthropic and Gemini rates are copied from the providers' official pricing pages named in its `_comment`.
- **Per-chat label cardinality is bounded by a 30-day active window**, not
  by any Prometheus-side relabeling. Both aggregators skip
  sessions/transcripts untouched in the last 30 days before they're even
  parsed (pi and agy: file mtime; opencode: `session.time_updated`; Claude Code: the rules' 30-day range), so the
  number of distinct `session` label values in flight at any time roughly
  tracks Prometheus's own 30-day retention (`prometheus.yml`) instead of
  growing without bound as chat history accumulates.
- **Written straight into this host's node-exporter textfile dir, on the host that runs the monitoring stack.**
  node-exporter's `--collector.textfile.directory` only reads local files, and the sessions and the stack live on the same machine (`mac-mini-m4-pro`).
  The directory is `chmod 777` (see [modules/monitoring/options.nix](../monitoring/options.nix)) so this unprivileged agent can write into it, the same trust tradeoff already made for `$MONITORING_DATA_DIR` on a single-user, tailnet-only home server.

## Rejected Alternatives

- **Keeping the Claude Code JSONL aggregation next to OTel** - rejected; two sources for one agent would double-count unless every query picked one.
  Accepted cost: 30-day Claude Code panels under-report until OTel has 30 days of history.
- **opencode's `experimental.openTelemetry`** - rejected as a usage source; its config schema describes it as "OpenTelemetry spans for AI SDK calls", i.e. traces, not metrics, so the SQLite `session` table stays the source.

- **Pushing the `.prom` file over SSH (scp to `remoteHost`)** - the original design, removed on 2026-11-28.
  It never delivered a sample: the Nix `openssh` rejected the Apple-only `UseKeychain` line in `~/.ssh/config`, and this host has no `authorized_keys` for a same-host login anyway, while the script exited 0 so launchd showed success.
  Revisit only when a second machine with its own sessions needs to report; at that point make the remote target explicit and its auth tested.
- **A third-party opencode monitoring dashboard/exporter** - rejected;
  reading opencode's own SQLite `session` table directly is simpler than
  standing up another tool, and this repo already has direct-SQLite-read
  precedent ([modules/attic/attic-exporter.py](../attic/attic-exporter.py)).
- **Recomputing opencode's cost from raw tokens instead of reading
  `session.cost`** - rejected; opencode already computes this correctly
  (including whatever provider-specific pricing it knows about), so
  recomputing it would only risk disagreeing with the tool's own number.
- **Treating Zen free-tier and self-hosted-model sessions the same way** -
  rejected; only Zen free-tier has a real commercial equivalent worth
  approximating. Self-hosted models have no comparable market price, so
  giving them one would fabricate a number, not approximate one.
- **A price table as a Nix option (`mkOption`) instead of a plain JSON
  file** - rejected; nothing else in the flake needs to override individual
  prices from a host's `darwin.nix`, so an option would add indirection
  with no consumer, and `prices.json` is edited directly like any other
  static config file in this repo (see the top-level File Preference
  Policy).
- **Unbounded historical retention of every chat's cost series** -
  rejected; see the cardinality bullet above.
