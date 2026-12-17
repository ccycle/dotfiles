---
name: triage-prs
description: Triage open Forgejo PRs for this repo: rebase in each herdr worktree, push, wait for CI, fast-forward merge, and hand conflicts/red CI to that worktree's agent. Use for "merge what can be merged". Requires HERDR_ENV=1.
---

# Triage PRs

A PR is mergeable only when its head is on top of `origin/main` and its CI is green, because main allows fast-forward merges only and requires signed commits (see [mac-mini-m4-pro/darwin.nix](../../../modules/mac-mini-m4-pro/darwin.nix)).
Forgejo's `mergeable: true` ignores both.
Never use Forgejo's server-side rebase or "Update branch": they produce unsigned commits.

You do the clean path yourself with [triage.sh](scripts/triage.sh).
Only its failures go to the agent in the PR's worktree, which holds the PR's context.

## Steps

1. Run `triage.sh` in the background and wait for its exit notification.
   When PR numbers are given (as skill arguments or in the request), run `triage.sh <n>...` for exactly those PRs; run `triage.sh --all` only when no PR is named.
   With `--all`, it snapshots the open PRs with [prs.sh](scripts/prs.sh); that list is the scope of the run.
   A PR that opens later is reported at the end, not processed, unless the user asks.
   [order.sh](scripts/order.sh) puts PRs that share no files with the others first and overlapping ones last, so that only one side has to resolve the conflict; `triage.sh` prints that order.
   It prints one line per PR.
   Read only those lines; open the log it names only to explain a failure.
   Only one `triage.sh` runs per repository at a time, across worktrees: another run exits at once and names the holder's pid and herdr workspace.
   Rerun it with `--wait` to start after the holder finishes, against the main it left.

2. For each line that says `delegate to <pane>`, prompt that agent (below), wait for it, then run `triage.sh <pr>` again for that PR alone.
   The agent finishing its turn does not mean CI passed; `triage.sh` checks CI and signatures itself.
   A line `CI cancelled (no run failed)` is not a failure: the server or runner stopped the run, so nothing is delegated; push a new commit to rerun it, or wait.
   For a CI failure, find the cause with the [investigate-forgejo-ci skill](../investigate-forgejo-ci/SKILL.md) first and put it in the prompt.
   After two failed rounds on one PR, leave it and report it.

3. Report: PRs merged (number and head SHA), PRs left open with the reason, and PRs that appeared during the run.

## Delegating a failure

Use the pane from the `triage.sh` line as the target of `herdr agent` (see the [herdr skill](../../../modules/agents/skills/herdr/SKILL.md)); agents are not always named after their branch.
`triage.sh` skips a PR whose agent is `working` or `blocked`, unless that agent is the one running it; come back to it later, or report it if it stays blocked.
If the worktree has no agent (`none` in `prs.sh`), run `herdr tab create --cwd <worktree> --label <branch>`, then `herdr agent start <branch> --kind claude --pane <root_pane>`.

Send the prompt with `herdr agent prompt <pane> "<prompt>" --wait --timeout 3600000 >/dev/null`.
Do not read the agent's screen; the next `triage.sh` run is the verdict.
Fill in this template:

```text
PR #<n> (<branch>) needs a fix before it can merge. origin/main is now <origin/main sha>.
<Rebase conflict in <files>, from <PR or commit that landed>. Rebase onto origin/main and resolve by <keeping both changes | ...>.>
<CI failed on <head>: <failing context and the error line>. Fix it.>
Bar: verify-change passes for <affected profile>; every commit is signed (git verify-commit); push with git push --force-with-lease.
Do not merge the PR. Reply with one line: the new head SHA.
```

## Related skills

- [forgejo-create-pr](../../../modules/agents/skills/forgejo-create-pr/SKILL.md): how a PR agent pushes and monitors its own CI.
- [verify-change](../verify-change/SKILL.md): the check named in the agent's bar.
