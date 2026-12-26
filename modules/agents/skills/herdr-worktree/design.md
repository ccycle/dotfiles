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

## Merged branches

- **`--into` refuses a merged branch, and the overlap check skips one,** so follow-up work starts in a fresh worktree and a merged session can end.
  A PR rebased at merge leaves the branch outside the default branch's history, so `git cherry` patch equivalence decides that case.
- **A branch whose reflog has only its creation entry counts as unmerged even though its tip is an ancestor of the default branch.**
  Git alone cannot tell a fast-forward-merged branch from one created a moment ago with no commits, and the resend after "did not receive the prompt" targets exactly such a fresh branch.

## Default end-of-task PR instruction

- **The default lives in `dispatch.sh`'s `build_prompt()`, not in `SKILL.md` prose or per-caller prompts.**
  Every dispatched worktree prompt (both new worktrees and `--into`) passes through `dispatch.sh`, so appending the note there guarantees the receiving agent sees it even when the dispatcher forgets, and lets [dispatch.test.sh](scripts/dispatch.test.sh) enforce it mechanically without duplicating the text across caller skills.
- **The note leaves forge selection to `origin` rather than hardcoding Forgejo.**
  This skill is repo-agnostic and deployed globally across both Forgejo and GitHub checkouts, so the appended note names `forgejo-create-pr` for Forgejo and `gh pr create` plus `/reflect` for GitHub based on `git remote get-url origin`.
- **`dispatch.sh` does not regex-reject prompt text such as "do not push".**
  A user can legitimately ask for no push or no PR, and a literal phrase match would also trip on quoted text or narrower constraints (for example, "do not push to main"); the "unless the task above says otherwise" clause preserves explicit user requests while the dispatcher rule forbids inventing restrictions.

## Prompt delivery

- **Delivery is confirmed with herdr's own `agent prompt --wait`, not a per-kind detector.**
  On 2026-12-22 a fresh pi dropped its first prompt while still printing startup output, and herdr still answered `agent_prompted`; `--wait` returns `agent_prompt_stalled` for exactly that case, and pi reports `working` through its herdr integration even though screen detection is skipped, so one call covers every kind `dispatch.sh` starts.
  `--until working|blocked|done` returns as soon as the agent starts, so dispatch still does not wait for the task.
- **A stalled prompt is resent only after a second look.**
  A stall can also mean the agent got the text but reported `working` late (a cold local model), so before resending, `dispatch.sh` treats the prompt as received when the agent is now working or blocked, or when herdr's `agent_session` is a file path (pi's session file, created on the first user message) that exists. This keeps a slow start from getting the prompt twice.
- **Three attempts, then a hard failure naming the agent and pane.**
  The worktree is kept, because removing it is irreversible and the caller can resend with `--into`.

## Closing the dispatching top tab

- **A dispatch from the `top` workspace leaves a watcher that closes the dispatching tab once the worktree is gone.**
  Each top tab holds one request, and its work ends when the worktree is removed after the PR merges, so that is when the tab stops being useful.
- **One detached poller per dispatch, not a herdr plugin or a hook in the cleanup script.**
  The user picked watching the worktree's state over a `workspace.closed` plugin, which needed a plugin manifest, an installer entry, a CI copy and a tab record on disk.
  Polling `herdr worktree list` catches every removal path, including herdr's own UI; the cost is one sleeping process per open dispatch, lost on reboot, which then leaves the tab open.
- **A tab with several dispatches closes with its last worktree.**
  A watcher whose branch is gone exits without closing while another watcher for the same tab runs; two branches removed within one poll can leave the tab open.
