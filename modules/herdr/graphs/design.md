# herdr-graphs Design

## Purpose

With many herdr worktree sessions running in parallel, the user loses track of what each session is doing and, above all, of what the human must do now.
herdr-graphs gives one view that shows both the open human requests and the history of what agents did and verified, drawn as a DAG.
The [herdr-next](../../agents/skills/herdr-next/design.md) skill cannot answer this: it sees only the herdr agent status and a branch dependency file, so closed and `unknown` workspaces all look ready.
Its classification moves into the view layer, and it is retired once this tool works; it is not fixed in parallel.

## Non-Goals

- Extending dagr. Its contract is owned upstream. Only two ideas are borrowed: attempts are appended and never overwritten, and every verification outcome carries an evidence tier.
- A background daemon.
- Running completion check commands. A check is recorded for the agent that verifies; the verdict is what the agent records.

## Why This Structure

Three layers, each with one responsibility.

1. **Data:** an append-only event table in SQLite (WAL) under the XDG state directory, outside every worktree. Current state is a fold over events, so history is never lost and concurrent sessions never rewrite each other. Evidence is a pointer (commit, PR, `file:line`, output path), never prose.
2. **Ingest:** no daemon. A plugin `[[events]]` hook records what herdr reports, and `reconcile` reads the current workspaces, agents, worktrees, and PR states to catch what no hook delivered. While the view pane is open (view slice), it subscribes with the socket API `events.subscribe` and reconciles on opening.
3. **View (not built yet):** a herdr plugin pane showing the DAG and the open human requests. It reads the same tables as the CLI.

- **Ingest records observations; the fold opens and closes automatic requests.** Agent status, PR state, and worktree presence are events, and the four automatic request kinds are derived from them. The rules are then pure functions testable without herdr, and a corrected rule applies to past events too.
- **Automatic requests are edge-triggered.** A request opens when its condition becomes true, not while it stays true, so one the human closed by hand does not reappear. `idle` and `done` count as one resting state because herdr moves between them when a pane is looked at. The cost: a task whose only other request is closed while its agent rests gets no new `decide` request until the agent works and stops again.
- **`review` ranks between `manual` and `cleanup`.** It is opened only by agents and blocks less than a missing verification.
- **Attempts are derived, not recorded.** An attempt starts when a pane turns `working` or `blocked` and ends when it leaves both. Recording attempts in ingest would need the hook to read the state before deciding what to write, and a corrected rule would not reach past attempts. The session id is not part of an attempt because herdr's status event does not carry it.
- **An event is stored only when it changes something.** The check runs inside the append transaction, so concurrent hooks and a repeated `reconcile` cannot duplicate an observation.
- **The agent writes the question, herdr reports the block.** The status event carries no message, so an `answer` request shows the agent-opened question of the same task when there is one.

## Ingest

- **A task is matched by repository and branch, not workspace id.** Herdr gives a reopened worktree a new workspace id (see [herdr-attachments](../attachments/design.md)). The workspace id is used only for a task with no branch. When several tasks link one branch, the newest one owns it, so a reused branch name does not revive an old task.
- **Events of a workspace with no task are ignored.** Sessions nobody dispatched would add requests with no completion criteria to judge them by.
- **Tasks are registered by [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh),** which is where a task's completion criteria are written down. A prompt without them is refused, because a task with no criterion can never complete. `--into` adds no task: it continues the work of an existing one.
- **A closed pane or workspace is recorded as status `unknown`,** which closes its `answer` request without opening a `decide` request. A removed worktree does the same for every pane of its task.
- **PR state is read on workspace focus, for that workspace's task only,** so it stays fresh without polling or a cache lifetime. A merged or closed PR is not read again. While a task has no PR link and its worktree exists, `reconcile` asks each configured forge among the repository's remotes for a PR whose head is the task's branch, and records the link. A branch carries [one PR](../../claude/design.md), so the first match is the task's; `task link --pr` still sets it by hand.
- **PR lookups are shared with herdr-attachments through [pr-state](../pr-state/Cargo.toml),** a crate of its own so herdr-graphs does not build the picker's dependencies. Each plugin keeps its own `[forges]` table because each rejects unknown keys; a test keeps the two equal.
- **Hooks can arrive out of order,** since herdr runs each as its own process. The next status change or `reconcile` corrects the state.

## Rejected Alternatives

- **A dagr extension:** depends on an upstream contract.
- **A launchd daemon for ingest:** one more always-running process to supervise for data only the view reads.
- **One JSONL file per writer:** ordering and validating references across files would be rebuilt by hand.
- **Text-only completion criteria:** nothing tells the verifier what to run.
- **Command-required completion criteria:** some criteria can only be judged by a person.
- **Closing requests only by hand:** stale requests would bury the live ones.
- **Time-threshold `decide` requests:** a stopped agent with unverified criteria already needs a decision.
- **A separate repository:** the tool is deployed and configured with the rest of this herdr setup.

## Plugin Event Hooks

A plugin `[[events]]` hook can subscribe to `pane.agent_status_changed`, so agent status is recorded even when no view pane is open.

Measured on herdr 0.9.5 (2026-12-28) with a throwaway server and a linked probe plugin:

- Linking a manifest with `on = "pane.agent_status_changed"` produced no warning, while the control `on = "no.such_event"` produced `unknown event 'no.such_event'`.
- A fake agent going through working, blocked, and idle ran the hook three times, each `succeeded` in `herdr plugin log list`.
- `HERDR_PLUGIN_EVENT_JSON` was `{"event":"pane_agent_status_changed","data":{"type":"pane_agent_status_changed","pane_id":"w1:p1","workspace_id":"w1","agent_status":"blocked","agent":"claude"}}`: pane, workspace, status, and agent kind, with no message.
- `worktree_created`, `worktree_opened`, and `worktree_removed` carry the branch and `repo_key`; `workspace_focused` carries only the workspace id.
