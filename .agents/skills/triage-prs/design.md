# PR Triage Design

## Agents Merge Their Own Green PRs

PRs used to wait hours for a human to say "merge" although CI finishes in minutes
(last 100 merged PRs, measured 2026-12-25: CI-green-to-merge p90 5.9 h, final CI run p90 2.8 min).
So an agent merges its own PR once CI is green, and green CI is the whole merge bar.

## No Hold for Expectation Changes

A PR that edited or deleted a golden, assertion, e2e spec or fixture, or existing test used to wait for the user's approval, because CI can tell whether code meets the expectations but not whether the expectations are right.
The hold was removed on 2026-12-26: so many PRs touch tests that they piled up waiting, which brought back the delay agent-side merging exists to remove.

The cost: no human sees a golden or test change before it merges, so a PR that redefines "correct" wrongly passes CI and lands.

- A path-based allowlist (as in the [automerge gate](../../../modules/forgejo/automerge-gate/design.md)) was not used either: it holds back every PR outside a few directories.

## One Run Uses One Version of the Scripts

An agent runs `triage.sh` for its own PR from its own worktree, so the rebase replaces the running scripts, and the old `triage.sh` would call new helpers.
The run therefore re-executes itself, keeping the lock, when its worktree's HEAD moved.
Running from a copy outside the worktree was not used: the scripts reach their repository and sibling skills by relative path.

## Non-Goals

- Web UI Playwright e2e runs in CI: they need the services and browsers of each stack, which the macOS host runner does not provide per PR.
- The comin health gate's enforce mode, and the host automerge daemon: both deploy or merge without an agent, which agent-side merging does not cover.
