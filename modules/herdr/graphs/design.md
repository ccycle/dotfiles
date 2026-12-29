# herdr-graphs Design

## Purpose

With many herdr worktree sessions running in parallel, the user loses track of what each session is doing and, above all, of what the human must do now.
herdr-graphs gives one DAG of what agents did and verified, narrowed by a search query; "what must the human do now" is the saved query `@human`, not a separate mechanism.
The [herdr-next](../../agents/skills/herdr-next/design.md) skill cannot answer this: it sees only the herdr agent status and a branch dependency file, so closed and `unknown` workspaces all look ready.
Its classification moves into the view layer, and it is retired once this tool works; it is not fixed in parallel.

## Non-Goals

- Extending dagr. Its contract is owned upstream. Only two ideas are borrowed: attempts are appended and never overwritten, and every verification outcome carries an evidence tier.
- A background daemon.
- Running completion check commands. A check is recorded for the agent that verifies; the verdict is what the agent records.

## Why This Structure

Three layers, each with one responsibility.

1. **Data:** an append-only event table in SQLite (WAL) under the XDG state directory, outside every worktree. Current state is a fold over events, so history is never lost and concurrent sessions never rewrite each other. Evidence is a pointer (commit, PR, `file:line`, output path), never prose.
2. **Ingest:** no daemon. A plugin `[[events]]` hook records what herdr reports, and `reconcile` reads the current workspaces, agents, worktrees, and PR states to catch what no hook delivered. The view pane reconciles when it opens.
3. **View:** a herdr popup pane (plugin action `open-view`, bound in [the herdr config](../config.toml)) with a query box prefilled with `@human` that renders the same tree as `herdr-graphs query` and re-renders on every edit. Enter focuses the selected line's task workspace, found the way ingest finds a task's owner; the ack key records `ack` for it. `herdr-graphs query` stays the view for agents and shells.

- **The query box is fzf, as in the herdr-attachments picker.** fzf with `--disabled` treats the input line as a query box and reloads the list from `pane-lines` on each change; rustyline reads one line at a time and cannot redraw the tree as it is typed, and a TUI framework would rebuild what fzf already does.
- **No `events.subscribe` in the pane.** Hooks write to the store while the pane is open, and every edit or ack re-reads the store, so a subscription would only refresh a list nobody is editing.

- **Ingest records observations; the fold derives attributes.** Agent status, PR state, and worktree presence are events. The fold turns them into level-triggered attributes on nodes, each a pure function of the events, so the rules are testable without herdr and a corrected rule applies to past events too.
- **Attributes, not requests.** An earlier version opened and closed edge-triggered requests in the fold. Their open/close rules took most of the fold and its tests, and the listing could only be ranked, not narrowed. An attribute states what is true now, and a query picks the combination that needs the human:

  | Was                        | Now                                              |
  | -------------------------- | ------------------------------------------------ |
  | answer                     | task `status:blocked`                            |
  | decide                     | task `status:resting criteria:unverified -acked` |
  | manual                     | criterion `verdict:inconclusive`                 |
  | cleanup                    | task `complete pr:merged worktree:present`       |
  | agent question, review ask | `type:ask open`                                  |

  `idle` and `done` are one `status:resting` because herdr moves between them when a pane is looked at. A task's status is the most urgent of its panes: blocked, then working, then resting, else unknown. A task with no linked PR never reaches `pr:merged`, so it does not show as cleanup until a PR is linked and merged.

- **An ack replaces "a dismissed request does not reappear".** Level-triggered attributes would show a resting task with unverified criteria on every query until it changes. `ack` records that the human saw the task and leaves it; it is void once the next attempt starts, so a later stop shows again. The cost: an acked task stays hidden while its agent rests, however long that is.
- **Only the criterion carries `verdict:`.** A verification node records `recorded:<verdict>`, so a superseded INCONCLUSIVE verification does not keep a settled criterion in `@human`.
- **Agents ask, humans answer.** An `ask` node is opened by an agent and closed by recording the human's answer. The status event carries no message, so a blocked agent writes its question as an ask.
- **Retired request events are skipped on read.** Stored `request_opened` and `request_resolved` rows stay in the append-only table; the store does not hand them to the fold.
- **Attempts are derived, not recorded.** An attempt starts when a pane turns `working` or `blocked` and ends when it leaves both. Recording attempts in ingest would need the hook to read the state before deciding what to write, and a corrected rule would not reach past attempts. The session id is not part of an attempt because herdr's status event does not carry it.
- **An event is stored only when it changes something.** The check runs inside the append transaction, so concurrent hooks and a repeated `reconcile` cannot duplicate an observation.

## Query

- **The DAG is the data's own edges, never re-wired.** A task owns its asks, criteria, and attempts; an attempt owns its hypotheses; a verification hangs under the hypothesis or criterion it judges. Task dependencies are shown as references on the task line, not as edges, so a task appears once.
- **A filtered view shows matches and their ancestors up to the task,** with ancestors marked as context, so every match is read in place. Descendants of a match are not shown; the query says what to see.
- **The language is only what a query box needs:** whitespace-separated `key:value` terms ANDed, `-` negates, `|` separates OR groups, parentheses group, and `@name` expands a saved query. Matching is exact string comparison against precomputed attributes, so the parser holds no knowledge of attributes and a new attribute needs no parser change.
- **An empty query shows the whole DAG.** Empty or whitespace-only text matches every node, so clearing the query box is the overview. The cost: that list is long, and clearing the box no longer signals a missing query.
- **Saved queries are built in.** Only `@human` exists; a user-defined table waits for a second query worth naming.
- **Titles, not ids, in the text output.** Ids are in `--json` for agents.

## Ingest

- **A task is matched by repository and branch, not workspace id.** Herdr gives a reopened worktree a new workspace id (see [herdr-attachments](../attachments/design.md)). The workspace id is used only for a task with no branch. When several tasks link one branch, the newest one owns it, so a reused branch name does not revive an old task.
- **Events of a workspace with no task are ignored.** Sessions nobody dispatched have no completion criteria to judge them by.
- **Tasks are registered by [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh),** which is where a task's completion criteria are written down. A prompt without them is refused, because a task with no criterion can never complete. `--into` adds no task: it continues the work of an existing one.
- **A closed pane or workspace is recorded as status `unknown`,** which is neither blocked nor resting. A removed worktree does the same for every pane of its task.
- **PR state is read on workspace focus, for that workspace's task only,** so it stays fresh without polling or a cache lifetime. A merged or closed PR is not read again. While a task has no PR link and its worktree exists, `reconcile` asks each configured forge among the repository's remotes for a PR whose head is the task's branch, and records the link. A worktree can be removed before its workspace is ever focused, so the link and state are also looked up once on `worktree.removed`; `reconcile` does not ask for absent worktrees, or a task with no PR would be queried forever. A branch carries [one PR](../../claude/design.md), so the first match is the task's; `task link --pr` still sets it by hand.
- **PR lookups are shared with herdr-attachments through [pr-state](../pr-state/Cargo.toml),** a crate of its own so herdr-graphs does not build the picker's dependencies. Each plugin keeps its own `[forges]` table because each rejects unknown keys; a test keeps the two equal.
- **Hooks can arrive out of order,** since herdr runs each as its own process. The next status change or `reconcile` corrects the state.

## Nudge

Agents did not call `verify` on their own: on 2026-12-29 the store held 6 tasks, 28 criteria, and 0 verdicts. Registering is enforced by `dispatch.sh`, so recording results is enforced where the stop is seen.

- **herdr pushes, not a per-agent stop hook.** Dispatched agents can be claude, agy, opencode, or pi (see [route.sh](../../agents/skills/herdr-worktree/scripts/route.sh)), and each has its own hook system or none. The `pane.agent_status_changed` hook sees every kind's stop, so when a pane of a task turns resting with criteria that have no verdict, the hook sends it `herdr agent prompt` with one `herdr-graphs verify --criterion <id>` template per such criterion and the `ask open` route for a question to the user.
- **One nudge per attempt.** A `nudged` event names the attempt, and the fold marks it. The event is appended before the prompt is sent, so the append transaction's news check keeps concurrent hooks from sending twice. An agent that still does not record is left to `@human`, where a resting task with unverified criteria already shows; repeating the prompt would loop an agent that cannot judge a criterion.
- **No `--wait`, one line.** The hook returns while the agent works. The text is a single line, so no agent submits half of it at an embedded newline.
- **Nothing for a blocked pane or an unregistered workspace.** A blocked agent waits on the user, and a workspace with no task has no criteria.

## Rejected Alternatives

- **A dagr extension:** depends on an upstream contract.
- **A launchd daemon for ingest:** one more always-running process to supervise for data only the view reads.
- **One JSONL file per writer:** ordering and validating references across files would be rebuilt by hand.
- **Text-only completion criteria:** nothing tells the verifier what to run.
- **Command-required completion criteria:** some criteria can only be judged by a person.
- **Time-threshold decisions:** a stopped agent with unverified criteria already needs a decision.
- **A separate repository:** the tool is deployed and configured with the rest of this herdr setup.

## Plugin Event Hooks

A plugin `[[events]]` hook can subscribe to `pane.agent_status_changed`, so agent status is recorded even when no view pane is open.

Measured on herdr 0.9.5 (2026-12-28) with a throwaway server and a linked probe plugin:

- Linking a manifest with `on = "pane.agent_status_changed"` produced no warning, while the control `on = "no.such_event"` produced `unknown event 'no.such_event'`.
- A fake agent going through working, blocked, and idle ran the hook three times, each `succeeded` in `herdr plugin log list`.
- `HERDR_PLUGIN_EVENT_JSON` was `{"event":"pane_agent_status_changed","data":{"type":"pane_agent_status_changed","pane_id":"w1:p1","workspace_id":"w1","agent_status":"blocked","agent":"claude"}}`: pane, workspace, status, and agent kind, with no message.
- `worktree_created`, `worktree_opened`, and `worktree_removed` carry the branch and `repo_key`; `workspace_focused` carries only the workspace id.

Measured on herdr 0.9.5 (2026-12-29) with [agent-prompt-from-hook.py](tests/agent-prompt-from-hook.py): a hook that ran `"$HERDR_BIN_PATH" agent prompt <pane> <text>` when a fake claude pane turned idle got exit status 0 and `agent_prompted`, and the fake agent read the text from its input. The hook's environment carries `HERDR_BIN_PATH`, `HERDR_SOCKET_PATH`, and `HERDR_SESSION` of the session it runs in.
