---
name: reflect
description: Run a retrospective on the current herdr worktree session after its PR merges, dispatch the improvements it recommends, and remove the worktree. Use for /reflect, "reflect", "retrospective", "振り返り", or after opening a PR. Requires HERDR_ENV=1.
allowed-tools: Bash, Read, Write, AskUserQuestion
---

# Reflect

Run inside the herdr worktree whose task just finished, before it is removed: this conversation is the main evidence, and it dies with the worktree.

## 1. Wait for the merge

Take the PR number from this conversation (the PR this session opened); if there is none, ask the user.
Take `<remote>` from the same conversation: the git remote the PR's branch was pushed to (`git push ... <remote>`), which is not always `origin` (a clone may push to GitHub as `origin` and to Forgejo as `forgejo`).
Start [scripts/wait-for-merge.sh](scripts/wait-for-merge.sh) as a background Bash command (`run_in_background`) and end the turn; its completion wakes this session:

```bash
~/.claude/skills/reflect/scripts/wait-for-merge.sh <remote> <N>
```

The script only polls the PR state; it does not rebase, force-push, or merge when the base branch moves (final fast-forward rebasing happens serially at merge time via `triage-prs` or an explicit rebase).

- Exit 0, merged into the base branch its output names: fast-forward that branch's checkout (skills link into it), then continue below.
  If the fast-forward exits non-zero, relay its error to the user and continue anyway.
  ```bash
  ~/.claude/skills/reflect/scripts/fast-forward-base.sh <remote> <base>
  ```
- Exit 1, closed without merging: tell the user and stop.
- Exit 2: relay its error and stop. If `gh` failed because `rbw` is locked, hand off `rbw unlock` (herdr-tab-handoff skill), then start the wait again.

## 2. Collect findings

This conversation already holds most of the evidence; every extra tool call re-sends all of it, so gather what it lacks in one Bash call: the PR comments and the failed CI runs (GitHub: `gh pr view <N> --comments` and `gh pr checks <N>`; Forgejo: `fj -H <host> pr view <N> comments` and `<api>/actions/runs?status=failure` filtered to this branch or `#<N>`; `<api>` is the output of `~/.claude/skills/forgejo-create-pr/scripts/api-url.sh <remote>` and `<host>` its host part), and the permission prompts the user answered, which the conversation does not show when approved ([scripts/human-decisions.sh](scripts/human-decisions.sh): one TSV row per approved or rejected tool call, with the rule or check that stopped it; under Antigravity CLI it can list only rejections, see [design.md](design.md)).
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

## 4. Choose

Do not ask the user which improvements to start: start every improvement you would recommend, and skip the rest.
Skip an improvement whose value does not justify a PR the user must review, and one that a worktree in `herdr worktree list` already covers.
The final report lists each skipped improvement with its reason, so the user can start it later, and each dispatched branch, so the user can cancel it.

## 5. Act

- Memory entries: write them now.
- Everything else: one herdr worktree per chosen task.
  For each, write a self-contained prompt file (the finding, its evidence, the improvement, the completion criteria, relative paths only).
  Before writing a claim about what a file or command does, read the file at the cited lines or run the command in this session, and quote what you saw (`path:line` plus the line, or the command plus its output); the conversation's memory of the code is not evidence.
  Then run:
  ```bash
  ~/.claude/skills/herdr-worktree/scripts/dispatch.sh --name <kebab-name> --prompt-file <file> --base main --weight <light|heavy>
  ```
  `--base main`, never the current branch: it is the merged branch, and main may have moved past it.

Report the findings, the branches dispatched, and the improvements skipped with the reason for each.
Then continue with step 6.

## 6. Remove the worktree

Whether or not step 2 found anything, follow "Worktree Removal" in the [loop-engineering rules](../../rules/loop-engineering.md): it removes the worktree without asking when the PR is merged and nothing is pending.
