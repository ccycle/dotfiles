# herdr-worktree Design

## Quota-aware routing (`dispatch.sh --weight`)

- **Quota is read from Prometheus with PromQL, not from the `.prom` files that feed it.**
  The `agent:quota_remaining_ratio` recording rule already treats a window whose reset time has passed as fully remaining (see [the token-usage design](../../../token-usage/design.md)), so routing and the Token Usage dashboard read the same numbers.
  The cost is that `--weight` works only on the host that runs the monitoring stack; elsewhere the caller passes `--kind`.
- **The fallback order and thresholds are start values the user set on 2026-12-16** (Claude Code, then agy's Gemini group, then agy's Claude/GPT group, then local Ollama via pi, then opencode).
  Revisit them once Claude Code's OTel `skill.name` and `query_source` labels show which tasks actually spend the quota.
- **The local fallback is `pi` on the catalog's `codingAgentModel`, gated on Ollama's `/api/tags`.**
  `route.sh` reads the model and provider URL from [modules/llm-server/catalog.json](../../../llm-server/catalog.json) so the routing fallback and the server catalog cannot drift, and skips the candidate with a reason when the catalog is unreadable, the server is unreachable, or the model is not listed.
  `pi` already targets that Ollama provider and accepts a bare model id; `opencode` stays the last candidate for when the local model is unavailable.
  The health request runs on every dispatch (5 s timeout) even when a subscription candidate wins, trading one local HTTP call for not duplicating catalog knowledge into the skill.
- **Pressure downgrades the model before it changes the agent.**
  A candidate whose 5h window is filling, or whose weekly use runs ahead of the elapsed week, still takes the task with its light model; only a nearly exhausted window moves the task to the next agent.
  Checking weekly pace, not only the 5h window, keeps a busy week from exhausting the weekly quota while every 5h window looks healthy.
- **A candidate with no quota data is skipped, not assumed full.**
  No data means the collector never ran for that agent (no interactive Claude session yet, agy logged out), and dispatching blind is how a quota runs out unnoticed.
  `pi` (the local model) and `opencode` are the end of the chain and have no subscription quota.
- **"Notify" is the candidate summary `dispatch.sh` prints to stderr**, which the dispatching agent relays in its report.
  A push notification would add a new delivery mechanism for a decision the caller already sees.

## Overlap with open worktrees

- **A prompt that names a file another open worktree's branch changes refuses the dispatch instead of only warning.**
  The caller is an agent, and a warning printed after `herdr worktree create` leaves only an irreversible fix (removing the new worktree), so the check has to run before creation and stop there.
  The cost is a rerun with `--allow-overlap` when the overlap is a shared file touched by unrelated work (a settings file, a top-level aggregation file).
- **Overlap is a literal match of changed paths in the prompt text, not a parse of the prompt.**
  It catches prompts that cite files, which is how dispatch prompts carry evidence; a prompt that only names a directory or describes the work in prose passes unchecked.
