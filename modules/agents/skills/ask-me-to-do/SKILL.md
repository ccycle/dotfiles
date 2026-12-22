---
name: ask-me-to-do
description: "Minimize user cognitive load when requesting a confirmation or human-only action (GUI clicks, physical steps, interactive auth, private dashboards), or when offering to close a finished Herdr workspace or worktree. Not for clearly needed next steps: take those."
---

# Ask Me To Do

Whenever you need something from the user, never leave it as an open
plain-text question when a narrower form is available. There are three
distinct situations, and each has its own narrow form.

None applies to a next step that is clearly needed (investigating a
problem, following up approved work, opening a PR for an implied fix): do it
and report, per "Proceed, then explain" in `~/.claude/rules/loop-engineering.md`.

## 1. Decision needed (a "Confirm first" action only)

Only the actions listed under "Confirm first" in `~/.claude/rules/loop-engineering.md` need a decision from the user.
For any other uncertainty, choose the option you recommend and report it.

Before asking, fetch the latest state yourself: re-read the files, re-run
the commands, or re-query the service the decision depends on. Never ask
from memory or from an earlier turn's output; the state may have changed
since. Skip the question entirely if the fresh state already settles it.

Then use the interactive question tool (AskUserQuestion), never plain text:

- Make each question readable on its own: the user may see only the
  question dialog, not your earlier messages. State what is being decided
  and why it must be decided now, in one line each.
- Put the freshly fetched facts the choice hinges on (value, output, status,
  and when you fetched it) in the question text, so the user decides from
  current state without re-checking.
- Short, self-contained title per question.
- Concrete, mutually exclusive options. Each option's description says what
  changes if it is chosen, whether that is reversible, and its pros and cons
  per "Presenting Options" in the [global rules](../../rules/rules.md).
- Your recommended choice first, labeled `(Recommended)`, whenever you have
  one.
- Rely on the tool's built-in free-form escape — don't add your own "other"
  option.

Batch every question you can currently ask into one round rather than
asking one at a time and waiting between each.

## 2. Human-only action needed (something your tools can't do)

This is delegation, not a question — GUI clicks, physical steps,
interactive auth, reading a private dashboard, anything outside your tool
reach. Structure it to minimize the user's effort and the room for error:

- Give the **exact** action: a copy-pasteable command, or a precise,
  minimal instruction ("click X", "run: `...`") — never a vague
  description like "check whether service Y is up."
- State exactly what you need back:
  - If the possible results are enumerable, present them as
    AskUserQuestion options (e.g. "did it say active or failed?").
  - If the result is inherently free text (command output, an ID, an
    error message), ask for exactly that one piece of information —
    nothing more.
- Before asking whether a delegated action finished, measure the state yourself
  (the file, rbw item, commit, or tab output the action would change) and put
  what you measured in the question; ask only when the measurement cannot settle it.
- If it is a shell command the user should run in this session, suggest
  they prefix it with `!` so the output lands directly back in the
  conversation instead of being manually copy/pasted. Inside Herdr, use
  [herdr-tab-handoff](../herdr-tab-handoff/SKILL.md) instead.
- Do the interpretation yourself once the raw result comes back — never
  ask the user to summarize or judge it on your behalf.

## 3. Nothing else to do (close workspace or worktree)

This applies only inside Herdr (`test "${HERDR_ENV:-}" = 1` and `HERDR_WORKSPACE_ID` is set).
It applies only when no agent work under "Proceed, then explain" remains, no decision under section 1 remains, and no human-only action under section 2 remains.
Outside Herdr, state in one line that nothing is needed from the user.

Fetch the state the choice depends on first:

```bash
herdr workspace list | jq -c --arg id "$HERDR_WORKSPACE_ID" '.result.workspaces[] | select(.workspace_id == $id) | {label, linked: .worktree.is_linked_worktree}'
git branch --show-current 2>/dev/null || true
git status --short 2>/dev/null || true
~/.claude/skills/cleanup-worktrees/scripts/cleanup-worktree.sh --dry-run; echo "exit=$?"
```

Run `cleanup-worktree.sh --dry-run` only when `linked` is `true`.
Then ask through AskUserQuestion as in section 1.
Put the label, branch, `git status --short` output, and `--dry-run` output in the question text.
Each option's description says whether it is reversible and gives its pros and cons per "Presenting Options" in the [global rules](../../rules/rules.md).
Choose the options by the fetched state:

- Linked worktree that `cleanup-worktree.sh --dry-run` classifies as `SAFE` (exit 0):
  1. `Remove this worktree (Recommended)`: runs the command in [cleanup-worktrees](../cleanup-worktrees/SKILL.md) with no extra arguments (`cleanup-worktree.sh --force`).
     It deletes the checkout and closes the Herdr workspace.
     The checkout and scrollback cannot be restored; the merged commits stay in git history.
  2. `Close workspace only`: runs `herdr workspace close "$HERDR_WORKSPACE_ID"`.
     It closes the Herdr workspace and ends the session, and keeps the checkout on disk.
     `herdr worktree open` reopens it.
  3. `Keep it open`: does nothing.
- Linked worktree that `cleanup-worktree.sh --dry-run` does not classify as `SAFE` (non-zero exit, such as `NOT MERGED`, `IN PROGRESS`, `NEVER STARTED`, `REFUSED`, or a failed fetch):
  Never remove the worktree another way, because `cleanup-worktree.sh` is the only code path that removes a worktree (see the [cleanup-worktrees design](../cleanup-worktrees/design.md)).
  Put the classification in the question.
  1. `Keep it open (Recommended)`: does nothing.
  2. `Close workspace only`: runs `herdr workspace close "$HERDR_WORKSPACE_ID"`.
     It closes the workspace and ends the session, and keeps the checkout and its files on disk.
- Not a linked worktree (the main checkout, or a workspace outside git):
  Recommend `Keep it open` when the label is `top` or `git status --short` is non-empty; otherwise recommend `Close this workspace`.
  - `Close this workspace`: runs `herdr workspace close "$HERDR_WORKSPACE_ID"`.
  - `Keep it open`: does nothing.

Act on the answer:

- `Remove this worktree`, `Close workspace only`, or `Close this workspace`: give the final summary first, because removing or closing ends the session at once.
- `Remove this worktree`: run the command in [cleanup-worktrees](../cleanup-worktrees/SKILL.md) with no extra arguments and relay its output verbatim.
  Do not call `/cleanup-worktrees` through the Skill tool: it is user-invocation only.
- `Close workspace only` or `Close this workspace`: run `herdr workspace close "$HERDR_WORKSPACE_ID"`.
- `Keep it open`: do nothing.

## Rules

1. Never pose an open-ended free-text question when a structured choice
   covers it.
2. Fetch the latest state before every decision-type question, and state
   it in the question.
3. Every decision-type question goes through AskUserQuestion, readable
   without the preceding conversation, with a recommended option first
   whenever you have one.
4. Every delegated action is a concrete, minimal, copy-pasteable
   instruction — never vague.
5. Ask for the smallest possible piece of information back — a choice, a
   yes/no, or one specific value — never "tell me what happened."
6. Batch what you can ask now into one round; don't drip questions one at
   a time when several are already answerable.
7. If the question tool is unavailable, fall back to a numbered
   plain-text question, still narrow and with the recommendation marked,
   and wait for the reply.
8. Inside Herdr, when nothing else remains, ask whether to remove the worktree or close the workspace, using the options section 3 picks from the fetched state; outside Herdr, say in one line that nothing is needed.
