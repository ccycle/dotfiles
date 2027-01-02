# DAGlite Design

## Purpose

DAGlite is a task manager: a tree of issues, sub-issues, acceptance checks with outcomes, and questions, a status derived per issue, and a query language over them, usable from any shell without herdr.
It was built because, with many herdr worktree sessions running in parallel, the user loses track of what each session is doing and, above all, of what the human must do now.
herdr is one ingest source: its plugin records which issue each agent works on, who asked for it, and how far it has got; "what must the human do now" is the saved query `@human`, not a separate mechanism.
The [herdr-next](../../agents/skills/herdr-next/design.md) skill cannot answer this: it sees only the herdr agent status and a branch dependency file, so closed and `unknown` workspaces all look ready.
Its classification moves into the view layer, and it is retired once this tool works; it is not fixed in parallel.

## Non-Goals

- Extending dagr (upstream herdr-dagr, a different project): dagr is a run-graph viewer, not a task manager. Its contract is owned upstream, and DAGlite does not depend on it.
- A background daemon.
- Running a check's command on its own. No hook or reconcile runs one; it runs only when someone calls `daglite check run`.

## Why This Structure

The task model and the herdr integration are two crates. The [core](core/Cargo.toml) holds the data model, the status rules, the query language, the store, and the commands that write and read issues; it runs no herdr command, reads no `HERDR_` variable, and does not depend on [pr-state](../pr-state/Cargo.toml). The plugin crate in this directory holds the hook, `reconcile`, nudges, PR lookups, the `[forges]` config, the popup pane, and `jump`.

- **The core is a library with a thin binary of its own, and the plugin is the one `daglite` that is deployed.** The plugin manifest, [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh), and running agents call one `daglite` for both issue commands and `hook`, `reconcile`, and `pane`, so the plugin binary embeds the core's command enum and adds its own. Two deployed binaries would split one command line in two or need one to call the other. The core's binary is the same command with only the core's commands, so the core is used and tested without herdr.
- **The plugin depends on the core, so the core is its child directory** (`core/`), per the package-by-feature rule.
- **The requester is a function the caller passes to the core.** The core's binary passes "the human"; the plugin passes the lookup of the agent in `HERDR_PANE_ID`. The core cannot know which agent runs a command without an ingest source that does.

The task model has three layers, each with one responsibility.

1. **Data:** normalized tables and an event log in SQLite (WAL) under the XDG state directory, outside every worktree. Each command updates the tables and appends its event in one transaction, so concurrent sessions never rewrite each other and the history of who did what is kept.
2. **Ingest (the herdr plugin):** no daemon. A plugin `[[events]]` hook records what herdr reports, and `reconcile` reads the current workspaces, agents, worktrees, and PR states to catch what no hook delivered. The view pane reconciles in the background each time it opens.
3. **View:** `daglite query` in the core, and in the plugin a herdr popup pane (plugin action `open-view`, bound in [the herdr config](../config.toml)) with a query box prefilled with `@human` that renders the same tree as `daglite query` and re-renders on every edit. Besides jumping to the selected issue's agent, the pane takes the decisions that need no workspace: approve, defer, and a one-line answer to a question. A longer answer means jumping to the agent. `daglite query` stays the view for agents and shells.

- **The query box is fzf, as in the herdr-attachments picker.** fzf with `--disabled` treats the input line as a query box and reloads the list on each change; rustyline reads one line at a time and cannot redraw the tree as it is typed, and a TUI framework would rebuild what fzf already does.
- **The pane lists the stored state first and reconciles behind the list.** Reconcile asks herdr and the forges for current state and took 1.0 to 2.2 s on the live store (measured 2026-12-30), most of it PR lookups for issues with no PR link yet; reading the store takes about 15 ms. A background thread reconciles and then tells fzf, through its `--listen` socket, to reload with the query as it is by then, so the query box works while reconcile runs. A reconcile error goes into the header instead of being printed, since stderr would draw over fzf. fzf's `bg-transform` was tried first: in fzf 0.72 a `reload` it prints is not applied.
- **A pane line is short; the details are in the preview.** fzf does not wrap, and the attribute bracket of the `query` text output pushed the title off a popup-wide line. The preview (`daglite pane-preview`) shows what the line leaves out. The query still matches attributes, so what a line hides can still be searched. Lines lead with their state and non-issue lines are cut by display width to the list's share of `FZF_COLUMNS`, so the outcome stays on screen. Issue lines are not cut: what follows the title is short, and the title is the dispatcher's to keep short.
- **No `events.subscribe` in the pane.** Hooks write to the store while the pane is open, and every edit or key action re-reads the store, so a subscription would only refresh a list nobody is editing.
- **Approve and answer act on the selected line's own issue; jump and defer on its top-level issue.** A workspace belongs to the top-level issue, but approving the parent from a sub-issue line would pass checks nobody looked at. A question line does not match `@human`, so the answer key on an issue line takes that issue's oldest open question.
- **Jump brings up the issue's agent, resuming its recorded session when the agent is gone.** Both views go through one `jump`: it focuses a live agent of the issue; with none, it opens the issue's worktree (or a new tab in its open workspace) and runs `claude --resume` with the newest session `daglite session attach` recorded; when the session cannot be resumed (no worktree, a harness other than claude, no session id), it focuses the issue's open workspace, and with none open it refuses and names the reason. The point of selecting a stale issue is to talk to its agent again, and focusing a workspace whose agent is closed leaves the human to find and type the session id. The decision is a pure function of the stored issue, the live agent, and whether the worktree exists, so it is tested without herdr; [tests/jump-resume.py](tests/jump-resume.py) runs the herdr side against a throwaway server and a fake claude. Only claude is resumed: harnesses spell resume with different flags, so each needs its own command and its own test against that harness. The cost: an issue run by another harness whose workspace is closed gets an error, and the human restarts its agent by hand.

- **Ingest records observations; the status is derived.** Agent status, PR state, and worktree presence are stored as observed, and each issue's status is a pure function of them, so the rules are testable without herdr and a corrected rule applies to issues recorded before it.
- **Attributes, not requests.** An earlier version opened and closed edge-triggered requests. Their open/close rules took most of the code and its tests, and the listing could only be ranked, not narrowed. An attribute states what is true now, and a query picks the combination that needs the human.
- **One `status:` per issue, not several overlapping attributes.** Agent status, worktree presence, checks, and completion were separate attributes whose combinations had to be spelled out in every query. One status is what a person reads first. The order of the rules is the order of urgency: a finished issue is done whatever else holds; a deferred one stays quiet; anything waiting on the human outranks a PR in review; a worktree and agent that are gone make an unfinished issue stale.
- **`@human` is every status only a human can resolve.** `needs_human` waits for an answer or an approval, `in_review` for a review of the open PR, and `stale` for someone to restart or drop work that no agent will continue. Widening the saved query was chosen over new wait reasons, so each status keeps one meaning. The cost: a PR that the agent merges itself once CI is green shows briefly.
- **A resting agent keeps its issue in progress.** A stopped agent with unrecorded checks is nudged (see Nudge), and a check it cannot judge becomes inconclusive, which waits on the human. Showing every resting agent to the human would list each pause between two prompts.
- **Defer hides an issue the human has seen and leaves.** A waiting issue would show on every query until it changes. It returns when resumed or when a new agent run starts. The cost: a deferred issue stays hidden while its agent rests, however long that is.
- **Agents ask, humans answer.** A question is opened by an agent and closed by recording the human's answer. herdr's status event carries no message, so a blocked agent writes its question down.
- **A schema change starts a new store file, with no migration.** Older store files are never read, so no code for a retired schema is carried. The cost: history from before the change is not shown.
- **"Today" is an argument of the view, not read by the status rules.** `overdue` depends on the date, and passing it in keeps the rules testable with a fixed date.
- **An observation is stored only when it changes something.** The check runs inside the transaction, so concurrent hooks and a repeated `reconcile` cannot duplicate it.

## Query

- **The tree is the data's own edges, never re-wired.** An issue owns its sub-issues, questions, and checks. `blocked_by` issues are shown as references on the issue line, not as edges, so an issue appears once.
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
- **A sub-issue is done when closed; a top-level issue when its acceptance checks have passed and its PR, if it has one, is merged.** A sub-issue has no worktree, PR, or agent of its own to observe, so explicit `start` and `close` events are its only signals. It needs no acceptance check; a top-level issue does, since nothing else could complete it. A sub-issue inherits its parent's worktree path when it names none.
- **The requester is read, not claimed.** Under herdr, `issue add` records the agent of the pane in `HERDR_PANE_ID` (harness, model when herdr knows it, session id), or the human when the pane runs no agent or the variable is unset; the core's own binary always records the human. A flag would let any caller name anyone, and an agent asked to fill it in would be guessing. The working agent is attached with `daglite session attach`, because only the dispatcher knows which agent it started.
- **Worktree paths are stored canonical.** `/tmp` and `/private/tmp` name one directory on macOS, so comparing paths as given mismatches the same checkout.

## Ingest

- **An issue is matched by repository and branch, not workspace id.** Herdr gives a reopened worktree a new workspace id (see [herdr-attachments](../attachments/design.md)). The workspace id is used only for an issue with no branch. When several issues link one branch, the newest one owns it, so a reused branch name does not revive an old issue. Sub-issues link nothing, so observations land on the top-level issue.
- **Events of a workspace with no issue are ignored.** Sessions nobody dispatched have no acceptance checks to judge them by.
- **Top-level issues are registered by [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh),** which is where an issue's acceptance checks are written down. A prompt without them is refused before a worktree is created, because a top-level issue cannot be registered without one. `--into` adds no issue: it continues the work of an existing one. `--issue` links the new worktree to an issue registered earlier, such as a review follow-up, so the follow-up is not registered twice.
- **A closed pane or workspace is recorded as status `unknown`,** which is neither blocked nor working. A removed worktree does the same for every pane of its issue.
- **PR state is read on workspace focus, for that workspace's issue only,** so it stays fresh without polling or a cache lifetime. A merged or closed PR is not read again. While an issue has no PR link and its worktree exists, `reconcile` asks each configured forge among the repository's remotes for a PR whose head is the issue's branch, and records the link. A worktree can be removed before its workspace is ever focused, so the link and state are also looked up once on `worktree.removed`; `reconcile` does not ask for absent worktrees, or an issue with no PR would be queried forever. A branch carries [one PR](../../claude/design.md), so the first match is the issue's; `daglite issue edit --pull-request` still sets it by hand.
- **PR lookups are shared with herdr-attachments through [pr-state](../pr-state/Cargo.toml),** a crate of its own so daglite does not build the picker's dependencies. Each plugin keeps its own `[forges]` table because each rejects unknown keys; a test keeps the two equal.
- **Reconcile lists the worktrees of a repository once.** Every workspace and issue of one repository read the same `herdr worktree list`, so the listing is kept per repository root for one reconcile.
- **Hooks can arrive out of order,** since herdr runs each as its own process. The next status change or `reconcile` corrects the state.

## Nudge

Agents did not record outcomes on their own: on 2026-12-29 the store held 6 issues (then called tasks), 28 acceptance checks, and no outcome. Registering is enforced by `dispatch.sh`, so recording results is enforced where the stop is seen.

- **herdr pushes, not a per-agent stop hook.** Dispatched agents can be claude, agy, opencode, or pi (see [route.sh](../../agents/skills/herdr-worktree/scripts/route.sh)), and each has its own hook system or none. The `pane.agent_status_changed` hook sees every kind's stop, so when a pane of an issue turns idle or done with checks that have no outcome, the hook asks it through `herdr agent prompt` to record them, or to write down its question to the user. Human checks are left out, since the agent cannot pass them for the human.
- **One nudge per agent run.** The nudge is recorded before the prompt is sent, so concurrent hooks cannot send it twice. An agent that still does not record is left as it is until it works again; repeating the prompt at once would loop an agent that cannot judge a check.
- **No `--wait`, one line.** The hook returns while the agent works. The text is a single line, so no agent submits half of it at an embedded newline.
- **Nothing for a blocked pane or an unregistered workspace.** A blocked agent waits on the user, and a workspace with no issue has no checks.

## Coordinator

- **A human review is its own issue with no PR, and the work after it is a `--blocked-by` issue.** An issue with a PR completes only when the PR merges, so approving a review on it would not start the follow-up. A PR-less issue whose only check is a `--human-check` completes on approve, the blocked issue becomes ready, and the coordinator is told `ready=[...]`.
- **Comment rounds before the approve go through the graph's comment key.** The agent records its output as an artifact link on the issue; the human opens it, types a one-line comment, and daglite prompts the agent of the issue's pane to fix, republish to the same link, and stop. A comment is stored only once herdr delivers it: herdr types into a working agent, which reads it after its turn, and refuses a blocked one, which waits on its own question first (measured on herdr 0.9.5, 2027-01-02, with [agent-prompt-busy.py](tests/agent-prompt-busy.py)). Comments are not anchored to a place in the artifact, and there is no web view to write them in, since that would need a web server, which the user ruled out along with a daemon.
- **The target is the agent name `top`, not a pane id.** [open-top.sh](../open-top.sh) gives the first top agent that name on every machine, so the value is shared and not per-machine. herdr saves the name with the pane and restores it with the resumed agent, so `top` still resolves after a server restart; a pane id is a runtime id. Measured on herdr 0.9.5 (2027-01-01) with [coordinator-target-restart.py](tests/coordinator-target-restart.py). The cost: while the first top tab's agent is closed, no agent is named `top` and the notification is dropped until `open-top.sh` starts one, which takes the free name.

## Rename Transition

The package keeps a `herdr-graph` symlink to `daglite` for agents dispatched before the rename, whose prompts name the old command, and home-manager moves the old `herdr-graph` state directory to `daglite` once; both are removed once no worktree dispatched before the rename remains.

## Rejected Alternatives

- **A dagr extension:** depends on an upstream contract.
- **A launchd daemon for ingest:** one more always-running process to supervise for data only the view reads.
- **One JSONL file per writer:** ordering and validating references across files would be rebuilt by hand.
- **A command required on every acceptance check:** some checks can only be judged by an agent or a person.
- **Time-threshold decisions:** a stop with unrecorded checks is nudged as soon as it is seen.
- **A separate repository:** the tool is deployed and configured with the rest of this herdr setup.

## Plugin Event Hooks

A plugin `[[events]]` hook can subscribe to `pane.agent_status_changed`, so agent status is recorded even when no view pane is open.

Measured on herdr 0.9.5 (2026-12-28) with a throwaway server and a linked probe plugin:

- Linking a manifest with `on = "pane.agent_status_changed"` produced no warning, while the control `on = "no.such_event"` produced `unknown event 'no.such_event'`.
- A fake agent going through working, blocked, and idle ran the hook three times, each `succeeded` in `herdr plugin log list`.
- `HERDR_PLUGIN_EVENT_JSON` was `{"event":"pane_agent_status_changed","data":{"type":"pane_agent_status_changed","pane_id":"w1:p1","workspace_id":"w1","agent_status":"blocked","agent":"claude"}}`: pane, workspace, status, and agent kind, with no message.
- `worktree_created`, `worktree_opened`, and `worktree_removed` carry the branch and `repo_key`; `workspace_focused` carries only the workspace id.

Measured on herdr 0.9.5 (2026-12-29) with [agent-prompt-from-hook.py](tests/agent-prompt-from-hook.py): a hook that ran `"$HERDR_BIN_PATH" agent prompt <pane> <text>` when a fake claude pane turned idle got exit status 0 and `agent_prompted`, and the fake agent read the text from its input. The hook's environment carries `HERDR_BIN_PATH`, `HERDR_SOCKET_PATH`, and `HERDR_SESSION` of the session it runs in.
