# comin Health Gate Design

## Purpose

comin deploys every signed commit on `main` with no human watching.
A commit that activates cleanly but breaks a service leaves the host degraded until someone notices.
The gate watches each new system generation for a soak window and, when local Prometheus shows something new broke, switches back to the last generation that passed (enforce) or logs that it would (dry-run).

## Non-Goals

- Repairing `main`. The gate only restores the host; reverting the commit belongs to whatever `onRollbackCommand` runs.
- Judging health in general. The gate compares against what was already failing before the deploy, so a host that is broken before the deploy is not a reason to roll it back.
- Peer hosts. Federated series carry a `peer` label and are excluded; each host gates only its own deploys.
- Stopping comin. A commit pushed during a rollback can still be deployed alongside it.

## Judging regressions, not health

A rollback is triggered only by failing series that were absent from a baseline taken before the deploy.
Without the baseline, any endpoint or alert already failing for unrelated reasons would roll back every deploy.
The baseline is refreshed on every run while no generation is soaking, so it reflects the minutes just before the profile changed.
The gate keys off the system profile, which comin's `preActivation` moves before `/etc` and launchd change, so a run in the middle of activation already counts as soaking and cannot fold the deploy's own breakage into the baseline.
A Prometheus query that fails counts as a failing series of its own: a deploy that takes down monitoring cannot pass by hiding its failures, and a Prometheus that was already down is in the baseline.

Soak time is measured from the generation link's mtime, not from when the gate first saw it.
A generation the gate first sees after its window has passed (gate paused from the scheduled-jobs page, daemon down) has no trustworthy baseline, so it is adopted as known-good instead of judged.
Otherwise resuming a paused gate could roll back several deploys at once.

## Anti-oscillation

- Each generation is judged once. A failed generation is recorded and never judged or rolled back again, even if comin or a human re-activates it.
- The rollback target is the last generation that passed, by generation number (`darwin-rebuild --switch-generation`), not the profile's previous entry. With two deploys inside one soak window the previous entry is the unverified middle one, which is what `--rollback` would pick.
- A known-good generation is never judged, so a host that degrades after rolling back stays put instead of rolling back further.
- comin does not redeploy the failed commit: it skips a generation whose out path equals its last deployment (see the comin [design.md](../design.md)), so only a new commit on `main` replaces the restored generation.

## Why the launchd plist names `/run/current-system`

nix-darwin reloads a daemon during activation when its plist changes, which kills the job running the activation; that is how comin unloads itself (see the comin [design.md](../design.md)).
The gate runs `darwin-rebuild` from inside its own daemon, so its plist points at the command in `/run/current-system/sw/bin` and carries no store paths or environment.
The plist is then identical in every generation, and a rollback does not reload the gate under itself.
Settings live in the wrapper script, which changes freely between generations.
The launcher path that [launchd-names](../../launchd-names/design.md) puts in front of it is also the same in every generation.
A rollback can still cross a generation whose plist differs, so the gate sets `AbandonProcessGroup`: reloading it then kills only the gate script, not the activation it started.

## Rejected Alternatives

- Alertmanager webhook as the trigger: it reacts to alerts but has no notion of which deploy caused them or of a soak window, and a missed webhook means no rollback.
- Rolling back inside comin's activation (post-activation hook): the system is not settled yet, and alerts with `for:` durations cannot have fired.
- Judging absolute health without a baseline: see "Judging regressions, not health".
- A rollback rate limit (N per day): judging each generation once already bounds rollbacks to one per deployed generation.
