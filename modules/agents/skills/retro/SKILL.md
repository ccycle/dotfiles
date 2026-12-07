---
name: retro
description: Run a retrospective on the current herdr worktree session once its pull request (GitHub or Forgejo) is merged — wait for the merge in the background, find what went wrong or slow, let the user pick the improvements to do now, dispatch each picked task to its own herdr worktree, and when there is nothing to improve offer to remove the worktree. Use for /retro, "retrospective", "振り返り", or right after opening the PR for this session's work. Requires HERDR_ENV=1.
allowed-tools: Bash, Read, Write, AskUserQuestion
---

# Retro

Run inside the herdr worktree whose task just finished, before it is removed: this conversation is the main evidence, and it dies with the worktree.

## 1. Wait for the merge

Take the PR number from this conversation (the PR this session opened); if there is none, ask the user.
Start [scripts/wait-for-merge.sh](scripts/wait-for-merge.sh) as a background Bash command (`run_in_background`) and end the turn; its completion wakes this session:

```bash
~/.claude/skills/retro/scripts/wait-for-merge.sh <N> '<verify-command>'
```

`<verify-command>` is the local verification a rebased branch must pass before it is pushed, as in step 9 of the [forgejo-create-pr skill](../forgejo-create-pr/SKILL.md).
Whenever the base moves past the PR's head, the script rebases, verifies, force-pushes (on Forgejo through `mergeable.sh`, which also waits for green CI), and keeps waiting however often the base moves again; it never merges.

- Exit 0, merged: the script also fast-forwarded the base branch's checkout (skills link into it); continue below.
- Exit 3, merged but that fast-forward was refused: relay its error to the user, then continue below.
- Exit 1, closed without merging: tell the user and stop.
- Exit 4, still open but the rebase onto the moved base failed (conflict, verification, rejected push, or red CI): fix the cause the output names, push, then start the wait again. Never merge the PR.
- Exit 5, still open but the rebase is blocked on the user (signing failed because rbw is locked, or CI did not run): hand off the fix (herdr-tab-handoff skill for `rbw unlock`; the script runs [signing-ready.sh](../forgejo-create-pr/scripts/signing-ready.sh) before it rebases, so a locked signer stops it before a half-done rebase), then start the wait again.
- Exit 2: relay its error and stop. If gh failed because rbw is locked, hand off `rbw unlock` (herdr-tab-handoff skill), then start the wait again.

## 2. Collect findings

This conversation already holds most of the evidence; every extra tool call re-sends all of it, so gather what it lacks in one Bash call: the PR comments and the failed CI runs (GitHub: `gh pr view <N> --comments` and `gh pr checks <N>`; Forgejo: `fj -H <host> pr view <N> comments` and `<api>/actions/runs?status=failure` filtered to this branch or `#<N>`; `<api>` is the output of `~/.claude/skills/forgejo-create-pr/scripts/api-url.sh origin` and `<host>` its host part), and the permission prompts the user answered, which the conversation does not show when approved ([scripts/human-decisions.sh](scripts/human-decisions.sh): one TSV row per approved or rejected tool call, with the rule or check that stopped it).
Read a failed run's log only when the conversation does not explain the failure, and then only the tail of the failing step.

List each place where work was lost:

- the user corrected you or rejected a tool call
- an approach was tried, failed, and replaced
- a check failed after you reported done
- time went into finding something the repo could have told you
- a skill or script was wrong, missing, or unclear
- work waited on a human approval: a permission prompt, a confirmation question, or a handoff (sudo, `rbw unlock`, a pre-typed Herdr tab)

If nothing qualifies, say so in one line and go to step 6; skip steps 3 to 5.

Each finding states what happened, with evidence (the message, command, or CI run), and one concrete improvement.
Skip findings whose fix would only be "be more careful": an improvement must change a file, a check, or a memory.

## 3. Pick a destination for each improvement

- A mistake an agent could repeat: a check that makes it impossible (in a repo that has a `correct` skill, a task for it).
- A user preference or a fact about the environment that no file records: a memory entry.
- A broken or unclear skill, script, or doc: a fix to that file.
- A human approval that blocked progress: the narrowest change that removes it next time, such as an allowlist entry in the Claude Code settings, an approving hook, a script that runs without the prompt (`sudo -n` on a sudoers-allowed command), or a rule moving the action to "Proceed, then explain".
  Keep the approval when the action is irreversible, security-sensitive, or outward-facing; then say why in the finding instead of proposing a fix.
- Anything larger: a task with its own branch.

## 4. Ask

Ask with AskUserQuestion (multiSelect), one option per improvement, most valuable first.
Label each with its destination and put the evidence in the description.
Selecting an option is the approval to start it; do nothing for unselected ones.

## 5. Act

- Memory entries: write them now.
- Everything else: one herdr worktree per picked task.
  For each, write a self-contained prompt file (the finding, its evidence, the improvement, the completion criteria, relative paths only; tell it to open a PR when done and then use the retro skill).
  Before writing a claim about what a file or command does, read the file at the cited lines or run the command in this session, and quote what you saw (`path:line` plus the line, or the command plus its output); the conversation's memory of the code is not evidence.
  Then run:
  ```bash
  ~/.claude/skills/herdr-worktree/scripts/dispatch.sh --name <kebab-name> --prompt-file <file> --base main --kind claude
  ```
  `--base main`, never the current branch: it is the merged branch, and main may have moved past it.

Report the findings, what was picked, and the branches dispatched.
Then tell the user this worktree can now be removed (`/cleanup-worktrees`); never remove it yourself.

## 6. Offer to remove the worktree

Only when step 2 found nothing to improve.
Removal ends this session and cannot be undone, so it happens only on the user's answer to the question below.
The [cleanup-worktrees skill](../cleanup-worktrees/SKILL.md) is user-invocation only, so do not call it through the Skill tool.

Ask with AskUserQuestion, following the [ask-me-to-do skill](../ask-me-to-do/SKILL.md).
State that the PR is merged, that the retro found nothing to improve, and that removal is irreversible.
Options: `Remove this worktree (Recommended)` and `Keep it`.

- `Remove this worktree`: give the final report first, since this session ends with the removal.
  Then run the command in that skill's code block with no arguments and relay its output verbatim; the script refuses a worktree it does not classify as safe, and that refusal is the answer.
- Any other answer: do nothing.
