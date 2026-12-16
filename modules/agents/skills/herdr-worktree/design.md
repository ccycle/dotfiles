# herdr-worktree Design

## Quota-aware routing (`dispatch.sh --weight`)

- **Quota is read from Prometheus with PromQL, not from the `.prom` files that feed it.**
  The `agent:quota_remaining_ratio` recording rule already treats a window whose reset time has passed as fully remaining (see [the token-usage design](../../../token-usage/design.md)), so routing and the Token Usage dashboard read the same numbers.
  The cost is that `--weight` works only on the host that runs the monitoring stack; elsewhere the caller passes `--kind`.
- **The fallback order and thresholds are start values the user set on 2026-12-16** (Claude Code, then agy's Gemini group, then agy's Claude/GPT group, then opencode).
  Revisit them once Claude Code's OTel `skill.name` and `query_source` labels show which tasks actually spend the quota.
- **Pressure downgrades the model before it changes the agent.**
  A candidate whose 5h window is filling, or whose weekly use runs ahead of the elapsed week, still takes the task with its light model; only a nearly exhausted window moves the task to the next agent.
  Checking weekly pace, not only the 5h window, keeps a busy week from exhausting the weekly quota while every 5h window looks healthy.
- **A candidate with no quota data is skipped, not assumed full.**
  No data means the collector never ran for that agent (no interactive Claude session yet, agy logged out), and dispatching blind is how a quota runs out unnoticed.
  opencode is the end of the chain and has no subscription quota.
- **"Notify" is the candidate summary `dispatch.sh` prints to stderr**, which the dispatching agent relays in its report.
  A push notification would add a new delivery mechanism for a decision the caller already sees.
