---
name: cleanup-worktrees
description: Remove the current herdr worktree when its branch is merged to the base branch, whether the pull request was merged on GitHub or Forgejo (fast-forward, squash, or rebase). Runs only when the user types /cleanup-worktrees.
disable-model-invocation: true
allowed-tools: Bash
---

# Cleanup Worktrees

Run this from the worktree root and relay its output verbatim; do nothing else:

```bash
~/.claude/skills/cleanup-worktrees/scripts/cleanup-worktree.sh --force $ARGUMENTS
```
