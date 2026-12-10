---
name: git-rebase
description: Rebase the current branch onto a target branch with smart conflict resolution.
---

# Git Rebase

## Overview

Rebase the current branch onto a target base, resolving any conflicts by inspecting recent upstream history and integrating both sides of changes.

Arguments: `$ARGUMENTS`

## Workflow

1. **Pre-flight Check**
   - Run `git branch --show-current` to identify the current branch.
   - If on `main` or `master`, warn the user and abort — rebasing these branches is unsafe.
   - Run `git status` to check for uncommitted changes.
   - If `git status --porcelain` lists intent-to-add entries (` A <file>`, left by `git add -N`), run `git add <file>` on each first.
     `git stash` and `git rebase --autostash` refuse such entries with `Entry '<file>' not uptodate. Cannot merge.`
   - If unstaged or staged changes exist, run `git stash push -u -m "<unique-tag>"` and record the entry's SHA from `git stash list --format='%H %gs'`.
     Every worktree of the repository shares one stash stack, so another session may push or pop entries while this rebase runs.

2. **Resolve Target & Fetch**
   - Determine the rebase target from `$ARGUMENTS`:
     - No arguments or `origin`: fetch `origin`, target is `origin/main`.
     - Contains `/` (e.g. `origin/develop`): split into `<remote>/<branch>`, run `git fetch <remote>`, target is `<remote>/<branch>`.
     - Local branch name (e.g. `main`, `develop`): no fetch, target is that local branch.

3. **Execute Rebase**
   - Run `git rebase <target>`.

4. **Conflict Resolution Loop**
   - After each rebase step, run `git status` to check for conflicts.
   - For each conflicted file:
     - Run `git log -p -n 3 <target> -- <file>` to understand recent changes in the target branch.
     - Read the file to inspect conflict markers (`<<<<<<<`, `=======`, `>>>>>>>`).
     - Understand both sides:
       - `HEAD` (target / base branch): what the target branch has
       - Incoming (your branch): what your commits introduce
     - Resolution principles:
       - **Integrate both sides** — preserve the intent of each change.
       - If upstream deleted a line your branch modifies, **keep the modification** (prefer change over deletion).
       - If both sides touched the same logic differently, merge them logically rather than picking one blindly.
       - If a conflict is too complex or ambiguous, ask the user for guidance before proceeding.
     - Write the resolved content back and stage the file with `git add <file>`.
   - Run `git rebase --continue` to proceed to the next commit.
   - Repeat until `git status` shows no more conflicts and the rebase completes.

5. **Restore Stash**
   - If changes were stashed in step 1, run `git stash apply <sha>` with the recorded SHA.
     Files staged from intent-to-add come back as staged new files.
   - Find the entry's current `stash@{n}` with `git stash list --format='%gd %gs'` by its tag, then run `git stash drop stash@{n}`.

6. **Result Report**
   - Run `git log --oneline <target>..HEAD` to show the rebased commits.
   - List any files where conflicts were resolved.
   - Confirm the rebase completed successfully.
