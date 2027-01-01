# DAGlite Design

## Purpose

DAGlite is a task manager: a tree of issues, sub-issues, completion criteria with verdicts, asks, and attempts, a state derived per issue, and a query language over them, usable from any shell without herdr.
It was built because, with many herdr worktree sessions running in parallel, the user loses track of what each session is doing and, above all, of what the human must do now.
herdr is one ingest source: its plugin records which issue each agent works on, who asked for it, and how far it has got; "what must the human do now" is the saved query `@human`, not a separate mechanism.
The [herdr-next](../../agents/skills/herdr-next/design.md) skill cannot answer this: it sees only the herdr agent status and a branch dependency file, so closed and `unknown` workspaces all look ready.
Its classification moves into the view layer, and it is retired once this tool works; it is not fixed in parallel.

## Non-Goals

- Extending dagr (upstream herdr-dagr, a different project): dagr is a run-graph viewer, not a task manager. Its contract is owned upstream, and DAGlite does not depend on it. Only two ideas are borrowed: attempts are appended and never overwritten, and every verification outcome carries an evidence tier.
- A background daemon.
- Running completion check commands. A check is recorded for the agent that verifies; the verdict is what the agent records.

## Why This Structure

The task model and the herdr integration are two crates. The [core](core/Cargo.toml) holds the event types, the fold, the query language, the store, and the commands that write and read issues; it runs no herdr command, reads no `HERDR_` variable, and does not depend on [pr-state](../pr-state/Cargo.toml). The plugin crate in this directory holds the hook, `reconcile`, nudges, PR lookups, the `[forges]` config, the popup pane, and `jump`.

- **The core is a library with a thin binary of its own, and the plugin is the one `daglite` that is deployed.** The plugin manifest, [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh), and running agents call one `daglite` for both issue commands and `hook`, `reconcile`, and `pane`, so the plugin binary embeds the core's command enum and adds its own. Two deployed binaries would split one command line in two or need one to call the other. The core's binary is the same command with only the core's commands, so the core is used and tested without herdr.
- **The plugin depends on the core, so the core is its child directory** (`core/`), per the package-by-feature rule.
- **The requester is a function the caller passes to the core.** The core's binary passes "the human"; the plugin passes the lookup of the agent in `HERDR_PANE_ID`. The core cannot know which agent runs a command without an ingest source that does.

The task model has three layers, each with one responsibility.

1. **Data:** an append-only event table in SQLite (WAL) under the XDG state directory, outside every worktree. Current state is a fold over events, so history is never lost and concurrent sessions never rewrite each other. Evidence is a pointer (commit, PR, `file:line`, output path), never prose.
2. **Ingest (the herdr plugin):** no daemon. A plugin `[[events]]` hook records what herdr reports, and `reconcile` reads the current workspaces, agents, worktrees, and PR states to catch what no hook delivered. The view pane reconciles in the background each time it opens.
3. **View:** `daglite query` in the core, and in the plugin a herdr popup pane (plugin action `open-view`, bound in [the herdr config](../config.toml)) with a query box prefilled with `@human` that renders the same tree as `daglite query` and re-renders on every edit. Enter focuses the workspace of the selected line's top-level issue, found the way ingest finds an issue's owner; the ack key records `ack` for it. `daglite query` stays the view for agents and shells.

- **The query box is fzf, as in the herdr-attachments picker.** fzf with `--disabled` treats the input line as a query box and reloads the list from `pane-lines` on each change; rustyline reads one line at a time and cannot redraw the tree as it is typed, and a TUI framework would rebuild what fzf already does.
- **The pane lists the stored events first and reconciles behind the list.** Reconcile asks herdr and the forges for current state and took 1.0 to 2.2 s on the live store (measured 2026-12-30), most of it PR lookups for issues with no PR link yet; folding the store takes about 15 ms. A background thread reconciles and then tells fzf, through its `--listen` socket, to reload with the query as it is by then, so the query box works while reconcile runs. A reconcile error replaces the header instead of being printed, since stderr would draw over fzf. fzf's `bg-transform` was tried first: in fzf 0.72 a `reload` it prints is not applied.
- **A pane line is short; the details are in the preview.** fzf does not wrap, and the attribute bracket of the `query` text output pushed the title off a popup-wide line. A line carries a state word, the priority, the title, sub-issue progress, and the assignee; the preview (`daglite pane-preview`) shows the description, requester, assignee session, worktree, PR, due date, criteria with verdicts, and every attribute. The query still matches attributes, so what a line hides can still be searched. Other lines lead with their state too and are cut by display width to the list's share of `FZF_COLUMNS`, so the verdict stays on screen. Issue lines are not cut: what follows the title is short, and the title is the dispatcher's to keep short.
- **No `events.subscribe` in the pane.** Hooks write to the store while the pane is open, and every edit or ack re-reads the store, so a subscription would only refresh a list nobody is editing.

- **Ingest records observations; the fold derives attributes.** Agent status, PR state, and worktree presence are events. The fold turns them into level-triggered attributes on nodes, each a pure function of the events, so the rules are testable without herdr and a corrected rule applies to past events too.
- **Attributes, not requests.** An earlier version opened and closed edge-triggered requests in the fold. Their open/close rules took most of the fold and its tests, and the listing could only be ranked, not narrowed. An attribute states what is true now, and a query picks the combination that needs the human.
- **One `state:` per issue, not four overlapping attributes.** Agent status, worktree presence, criteria, and a completion flag were separate attributes whose combinations had to be spelled out in every query, and the completion flag equalled "every criterion verified" by construction. One state that the fold derives from all observations is what a person reads first, and `@human` is a single term, `state:waiting_human -acked`. The order of the rules is the order of urgency: a finished issue is done whatever else holds; a question for the human outranks a PR in review; a running agent is in progress; a worktree and agent that are gone make an unfinished issue stale.
- **A resting agent keeps its issue in progress.** A stopped agent with unrecorded verdicts is nudged (see Nudge), and a criterion it cannot judge becomes INCONCLUSIVE, which waits on the human. Showing every resting agent to the human would list each pause between two prompts.
- **An ack replaces "a dismissed request does not reappear".** A waiting issue would show on every query until it changes. `ack` records that the human saw the issue and leaves it; it is void once the next attempt starts, so a later stop shows again. The cost: an acked issue stays hidden while its agent rests, however long that is.
- **Only the criterion carries `verdict:`.** A verification node records `recorded:<verdict>`, so a superseded INCONCLUSIVE verification does not keep a settled criterion in `@human`.
- **Agents ask, humans answer.** An `ask` node is opened by an agent and closed by recording the human's answer. The status event carries no message, so a blocked agent writes its question as an ask.
- **A schema change starts a new store file, with no migration.** The store moved to `issues.db` when tasks became issues; the old `events.db` is never read, so the fold carries no code for retired event kinds. The cost: history from before the change is not shown.
- **"Today" is an argument of the view, not read by the fold.** `overdue` depends on the date, and the fold stays a pure function of the events so its rules are testable with a fixed date.
- **Attempts are derived, not recorded.** An attempt starts when a pane turns `working` or `blocked` and ends when it leaves both. Recording attempts in ingest would need the hook to read the state before deciding what to write, and a corrected rule would not reach past attempts. The session id is not part of an attempt because herdr's status event does not carry it.
- **An event is stored only when it changes something.** The check runs inside the append transaction, so concurrent hooks and a repeated `reconcile` cannot duplicate an observation.

## Query

- **The tree is the data's own edges, never re-wired.** An issue owns its sub-issues, asks, criteria, and attempts; an attempt owns its hypotheses; a verification hangs under the hypothesis or criterion it judges. `blocked_by` issues are shown as references on the issue line, not as edges, so an issue appears once. An issue line with sub-issues shows `progress:<done>/<total>` of its direct children.
- **A filtered view shows matches and their ancestors up to the top-level issue,** with ancestors marked as context, so every match is read in place. Descendants of a match are not shown; the query says what to see.
- **The language is only what a query box needs:** whitespace-separated `key:value` terms ANDed, `-` negates, `|` separates OR groups, parentheses group, and `@name` expands a saved query. Matching is exact string comparison against precomputed attributes, so the parser holds no knowledge of attributes and a new attribute needs no parser change.
- **An empty query shows the whole DAG.** Empty or whitespace-only text matches every node, so clearing the query box is the overview. The cost: that list is long, and clearing the box no longer signals a missing query.
- **Saved queries are built in.** Only `@human` exists; a user-defined table waits for a second query worth naming.
- **Titles, not ids, in the text output.** Ids are in `--json` for agents.
- **The 2D graph places each parent over its own children.** All edges into one layer turn on the same row, so the fans of different parents share that row. If each layer were centered on its own, those fans would overlap and merge into one line. A tree layout keeps each subtree in its own columns, so fans never meet. An issue with no parent hangs under its first blocker in the layer above. The cost: the canvas of a tree is one card slot per leaf, wider than the widest layer, and a `blocked_by` edge that leaves its subtree can still cross others.
- **The 2D graph shows one tree at a time, with the others in a sidebar.** The sidebar is a list with its own focus, so arrows pick a tree there and move nodes only after Enter; cycling trees with Tab was blind. While the list holds focus no node is highlighted and the keys that act on a node do nothing, so an issue is never approved or deferred unseen. The cost: one more key before moving in the graph. Side by side, every tree widened the one canvas and unrelated work shared a screen. A tree is a connected component over both `parent_id` and `blocked_by`, taken after completed issues are hidden, so it matches what is drawn. `blocked_by` counts because the graph draws it as an edge: splitting on `parent_id` alone would cut a drawn edge at the screen border and hide one end. The cost: two unrelated efforts joined by a single dependency share a screen, and a hidden completed issue that joined two trees splits them. A tree's progress counts its component before hiding, so completed work still counts while it is hidden. `Human:` and `Run:` in the header stay totals over all trees so waiting work in another tree is never out of sight; the off-screen arrows cover only the displayed tree.
- **The 2D graph waits for a key with `pselect`, SIGWINCH blocked everywhere else.** herdr recomputes a popup's percentage size when the outer terminal resizes and signals the pane (measured on herdr 0.9.5, 2027-01-01), so the graph only has to wake and redraw. A signal that arrives while a frame is drawn stays pending and ends the next wait, so the last resize of a drag is never lost. A reader thread plus a signal thread would do the same with more moving parts; the cost is a little `unsafe` libc code.

## Issues

- **Sub-issues, because one issue per worktree hid the work inside it.** With an issue only per dispatched worktree, the steps an agent took inside it were never recorded and the tree was one level deep. A dispatched agent first splits its work into sub-issues and marks each started and closed, so progress is visible while it works. Sub-issues are mandatory for dispatched agents: the dispatch prompt asks for them, because an agent that is not asked does not record them.
- **A sub-issue is done when closed; a top-level issue when its criteria are verified and its PR merged.** A sub-issue has no worktree, PR, or agent of its own to observe, so explicit `start` and `close` events are its only signals. It needs no completion criterion; a top-level issue does, since nothing else could complete it. A sub-issue inherits its parent's worktree path when it names none.
- **The requester is read, not claimed.** Under herdr, `issue add` records the agent of the pane in `HERDR_PANE_ID` (harness, model when herdr knows it, session id), or the human when the pane runs no agent or the variable is unset; the core's own binary always records the human. A flag would let any caller name anyone, and an agent asked to fill it in would be guessing. The assignee is set by flags, because only the dispatcher knows which agent it started.
- **Worktree paths are stored canonical.** `/tmp` and `/private/tmp` name one directory on macOS, so comparing paths as given mismatches the same checkout.
- **Requester fields are last-write-wins per field.** `issue edit` sets only the fields it names, so a later edit of one field never clears another.

## Ingest

- **An issue is matched by repository and branch, not workspace id.** Herdr gives a reopened worktree a new workspace id (see [herdr-attachments](../attachments/design.md)). The workspace id is used only for an issue with no branch. When several issues link one branch, the newest one owns it, so a reused branch name does not revive an old issue. Sub-issues link nothing, so observations land on the top-level issue.
- **Events of a workspace with no issue are ignored.** Sessions nobody dispatched have no completion criteria to judge them by.
- **Top-level issues are registered by [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh),** which is where an issue's completion criteria are written down. A prompt without them is refused, because an issue with no criterion can never complete. `--into` adds no issue: it continues the work of an existing one. `--issue` links the new worktree to an issue registered earlier, such as a review follow-up, so the follow-up is not registered twice.
- **A closed pane or workspace is recorded as status `unknown`,** which is neither blocked nor working. A removed worktree does the same for every pane of its issue.
- **PR state is read on workspace focus, for that workspace's issue only,** so it stays fresh without polling or a cache lifetime. A merged or closed PR is not read again. While an issue has no PR link and its worktree exists, `reconcile` asks each configured forge among the repository's remotes for a PR whose head is the issue's branch, and records the link. A worktree can be removed before its workspace is ever focused, so the link and state are also looked up once on `worktree.removed`; `reconcile` does not ask for absent worktrees, or an issue with no PR would be queried forever. A branch carries [one PR](../../claude/design.md), so the first match is the issue's; `issue edit --pr` still sets it by hand.
- **PR lookups are shared with herdr-attachments through [pr-state](../pr-state/Cargo.toml),** a crate of its own so daglite does not build the picker's dependencies. Each plugin keeps its own `[forges]` table because each rejects unknown keys; a test keeps the two equal.
- **Reconcile lists the worktrees of a repository once.** Every workspace and issue of one repository read the same `herdr worktree list`, so the listing is kept per repository root for one reconcile.
- **Hooks can arrive out of order,** since herdr runs each as its own process. The next status change or `reconcile` corrects the state.

## Nudge

Agents did not call `verify` on their own: on 2026-12-29 the store held 6 issues (then called tasks), 28 criteria, and 0 verdicts. Registering is enforced by `dispatch.sh`, so recording results is enforced where the stop is seen.

- **herdr pushes, not a per-agent stop hook.** Dispatched agents can be claude, agy, opencode, or pi (see [route.sh](../../agents/skills/herdr-worktree/scripts/route.sh)), and each has its own hook system or none. The `pane.agent_status_changed` hook sees every kind's stop, so when a pane of an issue turns idle or done with criteria that have no verdict, the hook sends it `herdr agent prompt` with one `daglite verify --criterion <id>` template per such criterion and the `ask open` route for a question to the user.
- **One nudge per attempt.** A `nudged` event names the attempt, and the fold marks it. The event is appended before the prompt is sent, so the append transaction's news check keeps concurrent hooks from sending twice. An agent that still does not record is left as it is; repeating the prompt would loop an agent that cannot judge a criterion.
- **No `--wait`, one line.** The hook returns while the agent works. The text is a single line, so no agent submits half of it at an embedded newline.
- **Nothing for a blocked pane or an unregistered workspace.** A blocked agent waits on the user, and a workspace with no issue has no criteria.

## Coordinator

- **A human review is its own issue with no PR, and the work after it is a `--blocked-by` issue.** An issue with a PR completes only when the PR merges, so approving a review on it would not start the follow-up. A PR-less issue whose only check is a `--human-check` completes on approve, the blocked issue becomes ready, and the coordinator is told `ready=[...]`. Comment rounds before the approve need nothing here: artifact comments already wake the agent that published the artifact.
- **The target is the agent name `top`, not a pane id.** [open-top.sh](../open-top.sh) gives the first top agent that name on every machine, so the value is shared and not per-machine. herdr saves the name with the pane and restores it with the resumed agent, so `top` still resolves after a server restart; a pane id is a runtime id. Measured on herdr 0.9.5 (2027-01-01) with [coordinator-target-restart.py](tests/coordinator-target-restart.py). The cost: while the first top tab's agent is closed, no agent is named `top` and the notification is dropped until `open-top.sh` starts one, which takes the free name.

## Rename Transition

The package keeps a `herdr-graph` symlink to `daglite` for agents dispatched before the rename, whose prompts name the old command, and home-manager moves the old `herdr-graph` state directory to `daglite` once; both are removed once no worktree dispatched before the rename remains.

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
