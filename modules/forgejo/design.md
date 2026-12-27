# Forgejo Module Design

## Why This Structure

**The SQLite DB sits on a Docker named volume, split out from the bulk
git data.** Forgejo's data tree mixes two very different things: bulk
git content (repositories, LFS objects, SSH host keys) and a small
SQLite database plus app state (config, attachments, sessions, queues,
indexers). The bulk content stays on the external drive via the
existing host bind mount — it's large, and it isn't SQLite, so
virtiofs is fine for it. The SQLite portion is overridden by a second,
more specific named-volume mount nested inside the same tree, moving
only the DB onto VM-internal storage. This is the same underlying fix
as [modules/pocket-id/design.md](../pocket-id/design.md) (host bind mounts on OrbStack are
served over virtiofs, and SQLite crashes with `SQLITE_BUSY` /
`SQLITE_IOERR_SHMLOCK` there as soon as a second process opens the
live DB), applied as a split rather than a full swap, since unlike
Pocket ID, most of Forgejo's data genuinely belongs on the external
drive.

The split relies on Docker mounting the more specific destination path
on top of the less specific one — the named volume shadows that one
subdirectory of the host bind mount. This was verified empirically
before relying on it: a fresh named volume mounted at that path is
auto-chowned to the container's app user by Forgejo's own entrypoint,
so no extra ownership handling was needed (unlike some other
named-volume migrations, Forgejo has no separate secret file that
needs its own bind mount).

## Rejected Alternatives

- **Moving all of `/data` (including git repositories and LFS objects)
  onto a named volume.** That data is large and not SQLite-fragile;
  keeping it on the external drive's host bind mount preserves
  host-visible backups and avoids consuming VM-internal disk space for
  content that doesn't need VM-internal storage.

## CI Runner: Host Execution, Config-File Registration

**The Actions runner (`runnerEnable`) runs jobs directly on the host
("host" label, no container isolation) rather than in a docker
container.** The whole point of running a runner on this always-on
Apple Silicon machine is to get a real `aarch64-darwin` `nix build` in
CI - a Linux container on this host can't produce that. Host execution
means job steps have full access to the machine; this is accepted here
because it's a single-user home server, not a multi-tenant CI farm, and
is why `runnerLabels` carries a doc warning against adding untrusted
workflows.

**Registration goes through `config.yaml`'s `server.connections` map
via `forgejo forgejo-cli actions register`, not the deprecated
`forgejo-runner register` subcommand.** The runner binary's own
`register` command is flagged deprecated upstream in favor of declaring
connections directly in the config file. The bootstrap script generates
a 40-hex-char secret once (`forgejo-cli actions generate-secret`,
guaranteed to match the format the server expects), persists it under
`runnerDataDir`, and re-runs `forgejo-cli actions register` on every
boot - that subcommand is documented as idempotent, so repeating it
with the same secret is safe and picks up name changes from a rebuild
without a manual re-registration step.

**`register` runs with `--keep-labels`; the runner's own `Declare` owns
the labels.** `register --labels` stores the raw `name:host` strings,
while the runner declares the bare names and Forgejo matches `runs-on`
by exact string. The bootstrap is not ordered after the runner (the
runner only waits for `config.yaml`, which already exists after the
first boot), so on 2026-11-28 (comin activation) and 2026-11-30 (host
restart) a `register` that landed just after `Declare` left the runner
polling with labels no job matches: no errors, runs stuck `waiting`
until a kickstart re-declared. A `runnerLabels` change therefore takes
effect when the runner restarts and declares, not when the bootstrap
re-runs.

**`runnerCapacity` is sized to two concurrent pushes' workflows, not to the host.**
Measured on 2026-11-29, no run ever overlapped another under the
generated default of one job at a time, so the seconds-long lint and
md-links jobs queued behind the minute-long verify job. Capacity went
to 3, then to 5 for a 4th workflow (`script-tests.yaml`). On 2026-12-26
a push started 6 workflows on 5 slots, 138 of the last 190 runs
overlapped another, and every workflow waited in queue (p90 148–188s,
max 361s for verify) even for 8–16s jobs, so push to all-green took p50
268s and p90 611s. The tape workflow was then dropped and lint and
md-links folded into one job, leaving at most 4 jobs per push; 8 slots
let two pushes run every job at once. `verify` does not add to this load
in parallel, because only one of its runs executes at a time (below), and
an overloaded CPU only slows the light jobs down, which is no worse than
the queue wait it replaces.
Raise the value further only after measurement shows queue wait with
all slots busy.

**Verify runs one at a time across all branches, through a concurrency
group without the ref.** Each run evaluates every profile in parallel.
On 2026-12-27 four branches' runs overlapped while ollama held a
26-37GB model in wired memory: swap filled, `nix build` processes sat
at 0% CPU, and a run that normally takes 38s (p50) spent over 10
minutes in the build. The ollama settings are kept, so the runs are
serialized instead. With `cancel-in-progress: false` and an explicit
group, Forgejo 16.0.2 holds a run until no run of the group is running
and no older one is pending, and cancels none
([`getConcurrencyCondition`](https://codeberg.org/forgejo/forgejo/src/tag/v16.0.2/models/actions/task.go)).
This differs from GitHub, where a newer pending run replaces an older
one and would leave that PR's required check unreported. A queued run
takes no runner slot, so the other workflows are unaffected. Two costs
are accepted: a superseded run of the same branch now runs to the end
(1 of the last 66 Verify runs had been cancelled), and a run whose path
gate skips the build waits in line too.

Rejected:

- **A host-wide lock around the build in `check.sh` or the workflow.**
  Every waiting job would hold a runner slot and spend its job timeout
  waiting, and the lock would need its own release handling for failed
  and cancelled jobs.
- **A second runner with capacity 1 and a label for Verify.** It would
  keep the per-branch cancellation, at the price of another daemon and
  registration.
- **Lowering `runnerCapacity`.** It would queue the light workflows as
  well.

**Workflows skip pushes to `main` (`branches-ignore: [main]`).**
`main` refuses direct pushes and allows only fast-forward merges, so
every commit that lands on it is a PR head that already ran every
workflow, and its commit statuses (including the required Verify
context) and Attic push stay attached to that SHA. A second run on
`main` re-checked the same tree: lint and md-links redid identical work,
and verify and script-tests gated on an empty `origin/main...HEAD` diff
and did nothing. On 2026-12-11, 64 of the last 200 runs were on `main`.
If `main` ever accepts direct pushes or non-fast-forward merges, put
`main` back in the trigger, because such commits would otherwise land
untested.

**Both `forgejo-cli` calls run as `-u git`, not the exec default.**
`docker compose exec` without `-u` attaches as root, and any
state-mutating `forgejo`/`forgejo-cli` subcommand (as opposed to
`--help`) fatally refuses to run as root at startup
(`MustInstalled()`'s root check) - confirmed by [the E2E suite](tests/e2e/design.md)
hitting exactly this before `-u git` was added. The existing
`forgejo dump` call in the backup job already had this right; the two
`forgejo-cli` calls here didn't, and would have crashed the exec (not
the server itself) on every real deployment.

**Branch protection has no "block force push" field to set.** The
Forgejo/Gitea branch-protection API (verified against the
`forgejo-sdk` Go struct, and confirmed empirically by [the E2E suite](tests/e2e/design.md)

- a force-push to a branch with only `enable_push`/`enable_status_check`
  set is in fact rejected) has no `enable_force_push`/`block_force_push`
  option; force-pushing a protected branch is simply disallowed as an
  inherent property of branch protection. `enable_push: true` +
  `enable_status_check: true` is what encodes "direct push allowed, CI
  required" here.

**`statusCheckContexts` has no default.** Per this repo's "no default
fallbacks for critical configuration" convention: the config value is
per-repo and per-workflow, so there's no single correct default to fall
back to, and [the E2E suite](tests/e2e/design.md) empirically confirmed the format is
`"<workflow name> / <job id> (<event>)"` (observed `"E2E / verify
(push)"` for a workflow named "E2E" with job id "verify"). Each new
`branchProtections` entry still needs its own value filled in by hand
from that pattern (or confirmed against the repo's Checks UI) - an
incorrect value here would silently block every merge on a check that
never reports.

## Push Mirror: GUI-Based Setup

**Push mirrors are set up via the Forgejo web UI, not the API.**
The `forgejo-mirror-bootstrap` daemon's role is limited to ensuring
mirrors configured in `services.forgejo.pushMirrors` exist on boot —
it skips creating one for repos that already have one, and only removes
the mirror remote's fetch refspec from GUI-created mirrors (see below).

### Initial Setup

1. Create the target repo on GitHub (empty, same name).
2. In Forgejo, open the repo > **Settings** > **Repository** > **Mirror Settings**.
3. Fill in:
   - **Git Remote Repository URL**: `https://github.com/<org>/<repo>.git`
   - **Authorization**: Username = `x-access-token`, Password = `<GitHub PAT>`
   - **Sync when new commits are pushed**: checked
4. Click **Add Push Mirror**.

### Token Rotation

1. In Forgejo, open the repo > **Settings** > **Repository** > **Mirror Settings**.
2. Delete the existing push mirror.
3. Add a new push mirror with the new PAT (same steps as initial setup).

No rebuild or restart required — the change takes effect immediately.
Re-adding the mirror brings back the fetch refspec described below, so kickstart `forgejo-mirror-bootstrap` afterwards.

### Why the bootstrap removes the mirror's fetch refspec

Forgejo 16 writes the push-mirror remote into the bare repo with `fetch = +refs/*:refs/*` next to `mirror = true`.
With that refspec, git treats every local branch as the remote's tracking ref, so when a `sync_on_commit` mirror push finishes it writes the branch values it pushed back into `refs/heads/*`.
A branch pushed while that mirror push is still running is silently reverted: the client's push and Forgejo's pre- and post-receive hooks all succeed, and one second later the server reflog shows `update by push` restoring the old head.
This was measured on 2026-11-30, when rebased force pushes to `ci-attic-push-dedupe` and `live-home-gen-regression` were undone and CI ran on the old heads.
A local reproduction (two bare repos, a 3-second `pre-receive` on the mirror target, a branch update during `git push --mirror`) reverts the branch with the refspec and keeps it without.
`git push --mirror` does not need a fetch refspec, so the bootstrap deletes it on every run.
Turning off `sync_on_commit` was rejected because it only shrinks the window to the 8h interval sync and delays GitHub by up to 8h.

### Verification

- **GUI**: Repo > Settings > Mirror Settings shows the active mirror.
- **API**: `curl -s -H "Authorization: token $FORGEJO_TOKEN" http://127.0.0.1:3000/api/v1/repos/<org>/<repo>/push_mirrors | jq .`
- **Logs**: `tail -50 /var/log/forgejo-mirror-bootstrap.log`

## API Token Management: Browser-Only, Not Scriptable

**Access tokens (`Settings > Applications`) can be listed and created via
the API, but not deleted or bulk-managed with an API token.** Forgejo's
`/api/v1/users/{username}/tokens` DELETE route hard-rejects any
API-token-based auth (`Authorization: token ...` or `user:token` as
Basic Auth) with `"auth method not allowed"`, even with a token scoped
`write:application`/`admin:application` — it requires real
username/password Basic Auth. This is intentional upstream hardening
(a leaked API token must not be able to mint or revoke other tokens for
the same account) and is unrelated to any site-wide `DISABLE_BASIC_AUTHENTICATION`
setting — Basic Auth with a token as the password works fine on every
other endpoint (e.g. `GET /api/v1/user`), just not this one.

On this instance the `ccycle` account has no usable local password to
begin with: it was created via OIDC auto-registration
(`FORGEJO__oauth2_client__ENABLE_AUTO_REGISTRATION=true` in
`compose.yaml`), which Gitea/Forgejo creates without a local password —
confirmed indirectly via `GET /api/v1/admin/users`, where `login_name`
is the Pocket ID subject UUID rather than the username (the tell for an
OIDC-auto-registered account). Temporarily setting a local password via
`forgejo admin user change-password` to unlock the Basic Auth route was
considered and rejected: Forgejo has no way to truly unset a password
afterward (only rotate it to another value), so it would leave a
password-login path permanently possible on an account that's meant to
be OIDC-only, for the sake of a one-off cleanup. **Bulk token deletion
is done by hand in the browser instead.**

### `fj` CLI: the token comes from a command, never from `keys.json`

**The `fj` package is patched ([cli/token-command.patch](cli/token-command.patch)) to read application tokens only from the command in `FJ_TOKEN_COMMAND`, which [cli/home.nix](cli/home.nix) points at the [agent credential](../agents/credentials/design.md).** Upstream `fj` 0.6.0 and 0.7.0 read the token solely from a plaintext `keys.json`; the open upstream request is [forgejo-contrib/forgejo-cli#452](https://codeberg.org/forgejo-contrib/forgejo-cli/issues/452). The patched `fj` fails hard when the variable is unset, the command fails, or it prints nothing; there is no fallback to `keys.json`.

`keys.json` still needs a host entry, because `fj` decides whether it is logged in from it. Register the host with a placeholder (`fj auth add-token -H <host> unused`); the placeholder is never sent. [fj-curl.sh](../../.agents/skills/investigate-forgejo-ci/scripts/fj-curl.sh) reads the same secret file.

### `fj` CLI: `auth logout` vs `auth add-key` disagree on host format

`fj -H https://<host> auth add-key <user>` and `fj auth logout <host>`
both operate on the same stored entry, but `add-key` normalizes the
`-H` value (scheme required) while `logout` expects the bare host with
no scheme, matching what `fj auth list` prints
(`user@host`, no scheme). Passing a scheme to `logout` silently no-ops
(`already not signed in`) against a host string that doesn't match
anything stored, so the real entry survives and the next `add-key`
fails with `key for <host> already exists`. Correct sequence:

```bash
fj auth logout forgejo.mac-mini-m4-pro.internal   # bare host, no scheme
fj -H https://forgejo.mac-mini-m4-pro.internal auth add-key ccycle  # scheme required here
```

## Backup: `forgejo dump` via the Existing Bind Mount

**The daily backup job writes into `dataDir/dumps` instead of a
separate volume.** `forgejo dump` runs inside the container with
`--file /data/dumps/...`, and `/data` is already the bind-mounted
external drive (see above), so the dump lands directly on host-visible,
already-backed-up storage with no extra `docker cp` step or volume
declaration. Retention pruning (`backupRetentionCount` generations) runs
on the host side against that same path for the same reason.
