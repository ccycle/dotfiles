# Review Gate Design

## Purpose

PRs used to wait hours for a human to say "merge" although CI finishes in minutes
(last 100 merged PRs, measured 2026-12-25: CI-green-to-merge p90 5.9 h, final CI run p90 2.8 min).
The review gate lets an agent merge its own PR once CI is green, and keeps a human in the loop only where CI cannot judge the change.

## Why Expectation Changes Are the Human Gate

CI can tell whether the code meets the expectations; it cannot tell whether the expectations are right.
A PR that changes code and leaves every golden, assertion, e2e spec or fixture, and existing test untouched is judged by CI alone.
A PR that edits or deletes one of them changes what "correct" means, and passing CI then only proves the code matches the new definition.
That decision stays with the user, so such a PR is `needs-human`.

- Adding a test only adds a constraint, so it stays `auto`; renaming one is a deletion plus an addition, so it does not.
- TUI goldens make UI changes fall under the same rule: a change that alters a tape's last frame has to update the golden, which turns the PR `needs-human`, and the PR body shows the golden diff and the recording.
- A path-based allowlist (as in the [automerge gate](../../../modules/forgejo/automerge-gate/design.md)) was not used: it holds back every PR outside a few directories, which is the delay this gate removes.

## Trust

- [triage.sh](scripts/triage.sh) runs the classifier from `origin/main`, never the PR's copy, and the gate's own directory is `needs-human`. A PR cannot loosen the rules that judge it and then merge on those rules.
- The gate is a policy for cooperating agents, not a security boundary: an agent can reach the merge API through the user's token anyway. The [automerge gate's security boundary section](../../../modules/forgejo/automerge-gate/design.md#security-boundary) covers what isolation would take.
- Git-quoted paths (newlines, unusual bytes) are `needs-human`, so a crafted name cannot hide an expectation file from the pattern match.

## Where the Verdict Lives

The `Review gate / Classify diff` job prints the verdict on the PR for people, and always passes.
`triage.sh` recomputes it locally from the same script and diff instead of reading it back from CI.

- A failing job for `needs-human` was rejected: the triage loop treats red CI as a code failure and would prompt the PR's agent to fix it.
- A commit status or label posted by the job was rejected: it needs a write token in a workflow that any PR can edit.

## Non-Goals

- Web UI Playwright e2e runs: the gate only classifies their `specs/` and `fixtures/` as expectations. Running them in CI needs the services and browsers of each stack, which the macOS host runner does not provide per PR.
- The comin health gate's enforce mode, and the host automerge daemon: both deploy or merge without an agent, which this gate does not.
