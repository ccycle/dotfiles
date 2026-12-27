---
name: investigate-forgejo-ci
description: Investigate a failing CI run on a Forgejo pull request in this repo (forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles) using fj and the Forgejo API. Use when a PR's CI is red or cancelled and the cause is unknown.
---

# Investigate Forgejo CI

Root-cause a failing `Syntax + Structure + Build` or `Formatter` CI job on a
Forgejo PR for this repo, without asking the user to open a browser.

## `fj` gotchas (learned the hard way)

- **`-R`/`-r` must come right after the top-level subcommand, before the
  action.** `fj pr -R origin status 17` works; `fj pr status -R origin 17`
  does not (`unexpected argument '-R'`).
- **`fj pr status` and `fj pr view` sometimes crash** with `Error: the
response from forgejo was not properly structured` when a job's log URL
  field can't be parsed as a relative URL. Don't retry these — fall back to
  `fj actions tasks` (below), which is unaffected.
- **`fj actions tasks` has no log-viewing subcommand.** Listing tasks only
  gives status/duration, not the failure detail — you still need the API
  call in the next section for the actual error.

## Workflow

1. **Identify the PR and its head commit**

   ```bash
   fj pr -R origin view <PR_NUMBER>
   ```

2. **Find the failing run's job log URL**

   ```bash
   modules/agents/skills/forgejo-create-pr/scripts/wait-for-ci.sh origin <head-sha> 1800 60
   ```

   Reuse its earlier output if you already ran it. Take the `log:` line of
   the failed run printed by
   [wait-for-ci.sh](../../../modules/agents/skills/forgejo-create-pr/scripts/wait-for-ci.sh).

   Without that output, list the failed run's jobs from its run id (fj's
   `#N` in `fj actions -R origin tasks`, or the number at the end of the
   run's `html_url`). fj's `#N` is not the job id, and a wrong job id
   returns another job's log instead of an error:

   ```bash
   curl -s "<api>/actions/runs/<run_id>/jobs" | jq '.[] | {id, name, status}'
   ```

   `<api>` is the output of
   [api-url.sh origin](../../../modules/agents/skills/forgejo-create-pr/scripts/api-url.sh).

3. **Fetch the full job log**

   The Forgejo job-logs endpoint is readable with an unauthenticated GET on
   this instance, so a read-only investigation needs no token (authenticated
   calls go through [scripts/fj-curl.sh](scripts/fj-curl.sh)). Fetch the
   `log:` URL, or `<api>/actions/jobs/<id>/logs` with an `id` from step 2:

   ```bash
   curl -s "<api>/actions/jobs/<id>/logs" -o /tmp/job.log
   ```

4. **Grep for the actual error**, not just any line containing "error" (Nix
   logs are noisy — package names like `errore`, `thiserror` match too):

   ```bash
   grep -nE '^[0-9TZ:.+-]+ error:|hash mismatch|Cannot build|panic:|FAIL' /tmp/job.log | tail -40
   ```

   Common Nix CI failure signature in this repo: `hash mismatch in
fixed-output derivation '<drv>': specified: <old-hash> got: <new-hash>`.
   This means a flake input that a `drv.nix` vendors (e.g. `vendorHash` /
   `npmDepsHash` / `cargoHash`) moved without the corresponding derivation's
   pinned hash being updated — grep the repo for the `specified` hash to find
   which `drv.nix` owns it, and update it to the `got` value.

5. **Verify the fix locally before pushing** — build the specific output
   (e.g. `nix build '.#gcx'` if `flake.nix` exposes it under `packages`),
   not the whole system closure, to keep the loop fast.

6. **Push and re-check** — after pushing, wait for the new head commit's CI
   with `wait-for-ci.sh` as described in step 8 of
   [the forgejo-create-pr skill](../../../modules/agents/skills/forgejo-create-pr/SKILL.md),
   not with `ScheduleWakeup` or a fixed `sleep`.

## When a run is cancelled, not red

A run with `status` `cancelled` in `<api>/actions/runs` was stopped by the server or runner; no step failed, and [wait-for-ci.sh](../../../modules/agents/skills/forgejo-create-pr/scripts/wait-for-ci.sh) exits 6 for it instead of 1.
Its `started` is the 1970 epoch (`1970-01-01T09:00:00+09:00`) when it was cancelled before a runner picked it up.

- Find the cause in `/var/log/forgejo-runner.log`: `UpdateTask returned task result RESULT_CANCELLED` lines carry the `task_id` and time of each stopped task.
- Check whether runs of other branches stopped in the same second (`<api>/actions/runs?status=cancelled`, compare `stopped`): if so, the server or runner stopped them all, and the code is not at fault.
- Rerun by pushing a new commit (or wait if the runner is being restarted); there is nothing to fix in the code.

## When CI is slow, not red

Run [ci-timing.sh](scripts/ci-timing.sh) with the number of 50-run pages to scan.
It splits time into queue wait and run time per workflow, reports push-to-all-green per commit, counts overlapping runs, and prints per-phase durations of the latest verify job.
Fix the largest bucket first.

## Reference

- Repo: `ccycle/dotfiles`, remote name `origin`.
- Forgejo API base: `https://forgejo.mac-mini-m4-pro.internal/api/v1/repos/ccycle/dotfiles`.
- `fj actions` has no `secrets`/`variables` read needed for this workflow —
  only `tasks`.
