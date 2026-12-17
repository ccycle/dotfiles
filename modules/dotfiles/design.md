# Dotfiles Checkout Design

## Purpose

Skills and configs are out-of-store symlinks into the main checkout, so the checkout went stale after PRs merged on Forgejo until someone pulled by hand.
The main checkout now fast-forwards itself whenever any fetch, from any worktree, advances `origin/main`.
The trigger is a config-based git hook on `reference-transaction`, scoped to the dotfiles checkout and its worktrees.
No daemon and no timer exist.

## Non-Goals

- Keeping main fresh while nothing fetches. The accepted trade-off is that main is stale until the next fetch.
- Updating branches other than main, or any worktree other than the main checkout.

## Rejected Alternatives

- Forgejo `post-receive`: it runs in Forgejo's bare repository inside its Docker container, so it cannot reach the host checkout.
- `receive.denyCurrentBranch=updateInstead`: it needs pushes into the checkout, but main only moves through Forgejo merges.
- Periodic launchd agent: it works, but it polls (288 fetches a day at 5 minutes) only to cover the time when no fetch happens, and the resident or periodic cost was explicitly unwanted.
- comin `postDeploymentCommand`: the mechanism must live in git config, not be tied to comin deploys.
- Pull on `git switch main` (`post-checkout`) or right before branch creation: pulling before branch creation is impossible with hooks, because the earliest hook (`reference-transaction` prepared) already receives the new branch's commit, and plain `git branch` triggers no `post-checkout`. The fetch trigger already keeps main fresh, so a switch-time hook adds little for its complexity.

## Constraints

Each guard in the hook looks redundant and is not; each was measured in a scratch repo.

- Git appends the hook arguments to the end of the configured command, and a non-zero exit in the preparing phase aborts the fetch. The trailing `|| true` absorbs both.
- Hooks run from a worktree get `GIT_DIR` pointing at that worktree's gitdir. Without unsetting it, the pull lands on the worktree's branch instead of main.
- Without filtering on the `origin/main` ref, the hook fires on every commit and checkout (HEAD, AUTO_MERGE, branch refs).
- The `gitdir:<dir>/` include condition matches both the main checkout and its worktrees; `gitdir:<dir>/.git/` does not match the main checkout itself.
