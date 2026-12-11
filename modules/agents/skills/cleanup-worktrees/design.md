# Worktree Lifecycle & Linear History

## Purpose

Clean up herdr-managed git worktrees once their branches are merged to
main, and enforce a linear (fast-forward-only) history on the main branch
so the commit log remains a single straight line. Worktree removal is an
explicit, interactive action — nothing removes a worktree automatically.

## Non-Goals

- Server-side branch protection. Forgejo settings (enable push protection,
  restrict merge style to fast-forward-only) are required for full enforcement
  but are outside this skill's scope.
- Deleting local branches after worktree removal. Branch deletion is a
  separate operation (`git branch -d`).
- Cross-repo or monorepo worktree management. One run handles the worktree
  it is started in.
- Forges other than GitHub and Forgejo/Gitea. An origin on any other host
  fails hard instead of guessing.

## How It Works

Two layers work together:

1. **Git hooks (event-driven)** keep the history linear locally (dotfiles
   only: `hooks/` at the repo root, installed with `just install-git-hooks`;
   other repositories need none of it):
   - `reference-transaction` — rejects any update of local `main` that would
     leave it different from `refs/remotes/origin/main`, covering direct
     commits, merges, rebases, cherry-picks, and `branch -f`. main is
     integrated only through Forgejo PRs.
   - `pre-push` — rejects every push to `main` on any remote, so a direct
     push to GitHub cannot bypass Forgejo and its push mirror.
   - There is deliberately **no `post-merge` hook**: cleanup is never
     automatic (see Rejected Alternatives).

2. **On-demand cleanup (human-invoked, script-decided)** handles worktree
   removal:
   - [scripts/cleanup-worktree.sh](scripts/cleanup-worktree.sh) — classifies and removes **the current
     worktree** from inside its session. The sole entry point. Every
     decision (sync, classify, refuse, remove) is an ordinary branch in the
     script, so the outcome is the same whoever runs it.
   - `/cleanup-worktrees` skill — user-invoked only
     (`disable-model-invocation`) and nothing but the script call. The
     human decides _when_ to clean up; the script decides _whether_ it is
     safe. The agent makes neither decision, so it has no judgment to get
     wrong and no procedure to re-derive.
   - The script is the only code path that removes a worktree.

3. **Repository hooks (optional)** carry everything that is true of one
   repository only. The script runs two executables from
   `.agents/cleanup-worktree/` of the worktree being removed, from the
   worktree root with `CLEANUP_WORKTREE_PATH`, `CLEANUP_WORKTREE_BRANCH` and
   `CLEANUP_BASE_BRANCH` set. A missing hook is skipped; a hook that exists but
   is not executable fails hard:
   - `check` is read-only and runs during classification, `--dry-run`
     included. A non-zero exit refuses the removal and its first stdout line
     becomes the reason.
   - `teardown` runs after confirmation and before the removal. A non-zero
     exit aborts the removal; whether an individual step may fail is the
     hook's decision.

## Worktree Classification

"Never started" worktrees are excluded from removal; "started then
discarded" worktrees are removal candidates. Three classification rules,
checked in order:

- **Work in progress (uncommitted changes):** excluded from removal.
  `git status --porcelain` in the worktree is non-empty, so the working
  tree may hold work the user has not committed.
- **Never started:** the branch reflog contains only the initial
  `branch: Created from` entry. Git topology alone cannot distinguish
  this from a fast-forward-merged branch (both have an empty
  `rev-list main..branch` and no diff from main), so the branch reflog
  is the deciding signal.
- **Started then discarded:** the reflog shows commit/rebase/merge/reset
  entries but the branch now points at a plain main commit (e.g. the
  work was rebased away or abandoned). These are removal candidates.

## Base Branch

The branch a worktree must be merged into is never an assumed `main`:
repositories differ (`main`, `master`, ...), and a wrong guess would
classify an unmerged branch as merged or the reverse.
[cleanup-worktree.sh](scripts/cleanup-worktree.sh) takes `--base`, and
otherwise reads the branch `origin/HEAD` points to; it fails when
`origin/HEAD` is unset instead of falling back to a name.

## Merged Detection

[branch-merged.sh](scripts/branch-merged.sh) decides "merged" in two steps.
The branch tip being an ancestor of the base is exact and needs no network.
Failing that, the branch counts as merged only when a merged pull request of
origin has exactly the branch tip as its head. GitHub's default merge styles
(squash, rebase) never make the tip an ancestor, so ancestry alone would
report every such branch as unmerged. Requiring the head to equal the tip
keeps commits pushed after the merge from being discarded.

The host comes from origin, as in the reflect skill's
[wait-for-merge.sh](../reflect/scripts/wait-for-merge.sh): `gh` for GitHub, the
`/api/v1` pull request list for other https hosts. The Forgejo query reads the
50 most recent closed pull requests, so a squash-merged branch older than that
reads as unmerged; the failure direction is a refusal, never a removal.

## Syncing the Main Checkout

[cleanup-worktree.sh](scripts/cleanup-worktree.sh) fast-forwards local main because it classifies against it, but it runs only when the user removes the worktree, which can be long after the merge.
Home-manager links skills and configs into the main checkout, and comin deploys a merge on its own schedule, so a stale main checkout leaves those links dangling until something pulls it.
The fast-forward that closes this gap therefore lives in the reflect skill's [fast-forward-base.sh](../reflect/scripts/fast-forward-base.sh), which the skill runs as soon as [wait-for-merge.sh](../reflect/scripts/wait-for-merge.sh) reports the merge.
The wait does not call it itself: it runs for hours from the main checkout's skill tree, and a merge that moves or renames the skill's files during that time would leave its call pointing at a missing file.

## Scope

The skill is global (`modules/agents/skills/`): worktree classification,
merged detection and removal use only git, herdr and the origin forge.
Everything that depends on one repository (this repo's vm-verify VM, e2e
stacks, static-reports output, and the home-manager live-config links) lives
in that repository's hooks, so the skill itself never names them. Dotfiles'
hooks are in `.agents/cleanup-worktree/`; the directory is not named
`worktree-*` because a global gitignore may ignore that pattern.

## Constraints

- Scripts need git, jq and herdr, plus `gh` for a GitHub origin and `curl` for
  a Forgejo one. They run from inside the target repository, never from where
  the skill is installed.
- `herdr worktree remove` requires a workspace ID (not a branch name), so
  scripts map the current directory to its branch/workspace via
  `herdr worktree list --json` and match on `path`.
- The main checkout is identified by `is_linked_worktree == false` and is
  never removable.
- Reflog-based detection is local-only and reflog entries expire (default
  90 days); a branch with no reflog is treated as never started
  (excluded from removal) to avoid deleting work the user may resume.

## Rejected Alternatives

- **Scripts that scan every worktree** (an all-worktree cleanup and a stale
  detector, carried over from the earlier hook-driven design). Removed: nothing
  called them, and removal is decided per worktree from inside its own session.

- **Automatic cleanup via `post-merge` hook.** Rejected. Instant cleanup
  sounded attractive, but a hook cannot confirm intent, so it can delete a
  worktree the user wants to keep (e.g. to inspect the merged diff or open
  the session again). Every removal now runs from inside the worktree's own
  session after it has seen the merge.
- **Cleanup script run from cron/systemd timer.** Rejected for the same
  reason: no interactive confirmation, and it cannot know which worktree
  the user is working in.
- **Agent-interpreted skill (agent reads the status and decides what to
  do next).** Rejected: the same status could lead to different actions
  per session, and the agent could talk itself into removing a worktree
  another way. The script's exit code is the decision.
- **Merge skill removing the worktree implicitly after merge.** Rejected:
  merging and deleting are different decisions.
  Outside the reflect skill, deletion stays an explicit user decision: the
  typed `/cleanup-worktrees`, or the user's answer to the "Worktree Removal"
  question in `~/.claude/rules/loop-engineering.md`. The reflect skill, which
  the user starts and which has already seen the merge, removes the worktree
  without asking when removal is recommended (PR merged, nothing pending);
  `cleanup-worktree.sh`'s safety classification still gates it.
- **Detecting merged branch via ORIG_HEAD in post-merge.** Rejected in
  favor of checking the current branch against `git merge-base
--is-ancestor` main. The ORIG_HEAD approach is fragile for squash merges;
  the ancestor check is idempotent and safe.
- **Ancestry as the only merged test.** Rejected once the skill went global:
  it misreads every squash or rebase merge on GitHub as unmerged. Pull request
  state from the host is the fallback.
- **Matching a merged pull request by branch name alone.** Rejected: a branch
  reused after its first pull request merged, or extended after the merge,
  would be removed with unmerged commits. The head must equal the tip.
- **Keeping the repo-specific teardown in the skill, or in a second skill the
  user runs too.** Rejected: the first makes the skill repo-scoped again, and
  with the second a forgotten run leaves VMs and containers behind. Hooks keep
  one command.
- **Naming the hook directory in a config file.** Rejected: a fixed path
  needs no extra setting that could be missing or wrong.
- **Detecting "never started" via git topology.** Rejected: a never-started
  branch and a fast-forward-merged branch are topologically identical
  (both are ancestors of main with zero unique commits). Only the branch
  reflog distinguishes them.
- **Deleting the local branch automatically after worktree removal.**
  Rejected to leave branch lifetime under user control.
