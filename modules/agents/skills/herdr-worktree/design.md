# herdr-worktree Design

## Quota-aware routing (`dispatch.sh --weight`)

- **Quota is read from Prometheus with PromQL, not from the `.prom` files that feed it.**
  The `agent:quota_remaining_ratio` recording rule already treats a window whose reset time has passed as fully remaining (see [the token-usage design](../../../token-usage/design.md)), so routing and the Token Usage dashboard read the same numbers.
  The cost is that `--weight` works only on the host that runs the monitoring stack; elsewhere the caller passes `--kind`.
- **The fallback order and thresholds are start values the user set on 2026-12-16** (Claude Code, then agy's Gemini group, then agy's Claude/GPT group, then opencode, then local llm-server via pi).
  Revisit them once Claude Code's OTel `skill.name` and `query_source` labels show which tasks actually spend the quota.
  On 2026-12-29 the user moved the local model behind opencode so it runs only once every hosted candidate is limited.
- **opencode is pinned to `opencode/deepseek-v4.1-flash-free` and skipped while that model is rate limited.**
  With no `--model`, opencode starts on the last model used anywhere, which can be the local one, so the pin keeps the opencode candidate hosted; it is the model dispatched opencode sessions used through December 2026.
  Its limit is the `agent="opencode"` series from [the token-usage collector](../../../token-usage/design.md), present only while a rate-limit error is recent.
  Unlike the subscription candidates, opencode with no series counts as not limited: no series is the normal state, and the cost is that a collector outage lets dispatch start opencode on a limited model.
- **When every candidate is limited and the local model is unavailable, `route.sh` exits non-zero and `dispatch.sh` refuses the dispatch** with the candidate summary, instead of starting an agent that cannot answer.
- **The local fallback is `pi` on the catalog's `codingAgentModel`, gated on `/v1/models`.**
  `route.sh` reads the model and provider URL from [modules/llm-server/catalog.json](../../../llm-server/catalog.json) so the routing fallback and the server catalog cannot drift, and skips the candidate with a reason when the catalog is unreadable, the server is unreachable, or the model is not listed.
  `pi` already targets that local provider and accepts a bare model id; it is the last candidate, reached only after opencode too is rate limited.
  The health request runs on every dispatch (5 s timeout) even when a subscription candidate wins, trading one local HTTP call for not duplicating catalog knowledge into the skill.
- **Pressure downgrades the model before it changes the agent.**
  A candidate whose 5h window is filling, or whose weekly use runs ahead of the elapsed week, still takes the task with its light model; only a nearly exhausted window moves the task to the next agent.
  Checking weekly pace, not only the 5h window, keeps a busy week from exhausting the weekly quota while every 5h window looks healthy.
- **A candidate with no quota data is skipped, not assumed full.**
  No data means the collector never ran for that agent (no interactive Claude session yet, agy logged out), and dispatching blind is how a quota runs out unnoticed.
  `pi` (the local model) has no quota, and opencode's rate-limit series is the exception described above.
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

## Following a dispatch to its end

- **[await-dispatch.sh](scripts/await-dispatch.sh) polls `herdr agent get` and `herdr worktree list` instead of blocking in `herdr agent wait`.**
  On herdr 0.9.5 a pending `herdr agent wait` never returns once the agent's workspace closes, and a finished worktree agent removes its own worktree, so the common end of a task would leave the caller waiting forever.
- **The worktree is identified by the agent's working directory, not by its branch.**
  An agent can leave its worktree on a detached HEAD while it works, and `herdr worktree list` then gives that entry no branch.
  [dispatch.sh](scripts/dispatch.sh) starts from a branch name, so it gives such an entry the name of the agent working in it, which `dispatch.sh` set to the branch.
- **It reports only a change after it started: a new finished turn (`completion_seq`) or a new question (`state_change_seq` while `blocked`).**
  A dispatched agent goes idle while it waits on CI or a reviewer, so a caller that re-arms on an idle or blocked agent must not be woken again at once by the state it has already seen; an `idle`/`done` flip with no new turn does not wake it.
- **The dispatching top tab stays open.**
  A watcher used to close it once the worktree was removed, but removal is when the top agent writes its completion report, so the close would discard the report; the user picked reading the report over automatic cleanup, and closes the tab by hand.
