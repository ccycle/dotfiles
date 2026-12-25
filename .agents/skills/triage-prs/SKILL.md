---
name: triage-prs
description: 'Triage open Forgejo PRs for this repo: rebase in each herdr worktree, push, wait for CI, fast-forward merge, and hand conflicts/red CI to that worktree''s agent. Use for "merge what can be merged". Requires HERDR_ENV=1.'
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

2. On a rebase conflict or a CI failure, `triage.sh` prompts the PR's agent itself and moves on to the next PR; it does not wait for the fix.
   For each line that ends in `prompted <pane>`, run `herdr agent wait <pane> --timeout 3600000`, then `triage.sh <pr>` again for that PR alone (see the [herdr skill](../../../modules/agents/skills/herdr/SKILL.md)).
   Do not read the agent's screen: the agent finishing its turn does not mean CI passed, and the next `triage.sh` run is the verdict.
   After two failed rounds on one PR, leave it and report it.
   A line ending in `fix it in this pane` means you are the PR's agent: fix it yourself.
   A line with `not delegated` or `prompting <pane> failed` names why; report it.
   A line `CI cancelled (no run failed)` is not a failure: the server or runner stopped the run, so nothing is delegated; push a new commit to rerun it, or wait.
   `triage.sh` skips a PR whose agent is `working` or `blocked`, unless that agent is the one running it; come back to it later, or report it if it stays blocked.
   A line `needs a human: review gate ...` means the PR changes a test expectation (see [the review gate design](design.md)); it is not merged.
   When the user asked you to merge that PR by number, rerun it as `triage.sh --approved <n>`; otherwise list it in the report for the user.

3. Report: PRs merged (number and head SHA), PRs left open with the reason (naming those that need a human), and PRs that appeared during the run.

## Related skills

- [forgejo-create-pr](../../../modules/agents/skills/forgejo-create-pr/SKILL.md): how a PR agent pushes and monitors its own CI.
- [verify-change](../verify-change/SKILL.md): the check named in the agent's bar.
