---
name: retro
description: Run a retrospective on the current herdr worktree session after its Forgejo PR is merged — find what went wrong or slow, let the user pick the improvements to do now, and dispatch each picked task to its own herdr worktree. Use for /retro (sent automatically by the retro-trigger launchd agent after a merge), "retrospective", "振り返り", or when merge-and-cleanup reports the PR as merged. Requires HERDR_ENV=1.
allowed-tools: Bash, Read, Write, AskUserQuestion
---

# Retro

Run inside the herdr worktree whose task just finished, before it is removed: this conversation is the main evidence, and it dies with the worktree.

## 1. Check the merge

The retro-trigger launchd agent ([scripts/retro-trigger.sh](scripts/retro-trigger.sh)) sends `/retro` to this session once the branch's PR is merged; it can also be run by hand.

Run `~/.claude/skills/merge-and-cleanup/scripts/merge-and-cleanup.sh` once.
Continue only if it reports the PR as merged; otherwise stop and tell the user the PR state.

## 2. Collect findings

This conversation already holds most of the evidence; every extra tool call re-sends all of it, so gather what it lacks in one Bash call: the PR with its comments (`fj pr view <N>` and `fj pr view <N> comments`) and the names of failed CI runs on the branch.
Read a failed run's log only when the conversation does not explain the failure, and then only the tail of the failing step.

List each place where work was lost:

- the user corrected you or rejected a tool call
- an approach was tried, failed, and replaced
- a check failed after you reported done
- time went into finding something the repo could have told you
- a skill or script was wrong, missing, or unclear

Each finding states what happened, with evidence (the message, command, or CI run), and one concrete improvement.
Skip findings whose fix would only be "be more careful": an improvement must change a file, a check, or a memory.

## 3. Pick a destination for each improvement

- A mistake an agent could repeat: a check that makes it impossible (in a repo that has a `correct` skill, a task for it).
- A user preference or a fact about the environment that no file records: a memory entry.
- A broken or unclear skill, script, or doc: a fix to that file.
- Anything larger: a task with its own branch.

## 4. Ask

Ask with AskUserQuestion (multiSelect), one option per improvement, most valuable first.
Label each with its destination and put the evidence in the description.
Selecting an option is the approval to start it; do nothing for unselected ones.

## 5. Act

- Memory entries: write them now.
- Everything else: one herdr worktree per picked task.
  For each, write a self-contained prompt file (the finding, its evidence, the improvement, the completion criteria, relative paths only; tell it to run `~/.claude/skills/merge-and-cleanup/scripts/merge-and-cleanup.sh` when done) and run:
  ```bash
  ~/.claude/skills/herdr-worktree/scripts/dispatch.sh --name <kebab-name> --prompt-file <file> --base main --kind claude
  ```
  `--base main`, never the current branch: it is the merged branch, and main may have moved past it.

Report the findings, what was picked, and the branches dispatched.
Then remind the user that `merge-and-cleanup.sh --remove` deletes this worktree.
