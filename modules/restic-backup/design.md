# Restic Backup Design

## Purpose

`mac-mini-m4-pro` is the only host that writes service data (Forgejo, Pocket ID, Immich, OpenCloud). `mac-mini-m4` is the backup receiver and cold standby. This module moves consistent copies of the writer's state to the receiver every day, in a form a compromised writer cannot erase.

## Non-Goals

- Automatic failover. Promoting `mac-mini-m4` is a manual, deliberate act (see Standby Transition).
- Two writers. Exactly one host runs the read-write services at any time; two would diverge with no merge path.
- Off-site copies. The receiver sits on the same tailnet and in the same building as the writer.
- Backing up the receiver's own data or anything outside the four services.

## Why This Structure

- **restic and rest-server run in OrbStack containers; launchd only orchestrates.** macOS privacy protection (TCC, Removable Volumes) denies every launchd job access to the external volumes, root daemons and the user's own agents alike, and even for Apple's `/bin/ls`. The only holder of that access on these headless hosts is `OrbStack.app`, so every read or write under `/Volumes` goes through a Docker bind mount, as the Forgejo, Immich and OpenCloud stacks already do. The launchd jobs keep what needs no volume access: reading sops secrets, `docker exec` dumps, and writing metrics. Sources are mounted read-only at their host paths, so snapshot paths are host paths and restore needs no translation.
- **Append-only receiver, prune on the receiver.** The REST server runs `--append-only`, so the writer's credential can add snapshots and nothing else; a test in this module proves a remote `forget --prune` fails. Retention needs deletion, so the weekly prune runs on the receiver against the repository directory directly, bypassing the server. The writer therefore never holds a credential that can delete history.
- **Authentication in rest-server, TLS in Caddy.** Caddy serves `backup.<host>.internal` with the host's internal CA, so writer-to-receiver traffic stays on port 443 and the Tailscale ACL is unchanged. The htpasswd file comes from sops at runtime; a Caddy `basic_auth` hash would have to live in the world-readable Caddyfile under `/etc`. `--private-repos` ties the user name to its own repository path.
- **Dumps instead of live files for databases.** Each stateful service is captured the way its own design says is safe:
  - Forgejo: the daily `forgejo dump` already in [the Forgejo module](../forgejo/design.md); the backup refuses to run if no dump is newer than two days, so a broken dump job cannot hide behind an old file.
  - Pocket ID: `pocket-id export` run inside the container (the image has no `sqlite3`, so `.backup` is not available), plus the encryption key file, which the export does not contain. The live SQLite file is never read from the host, per [the Pocket ID design](../pocket-id/design.md).
  - Immich: `pg_dumpall` from the database container, next to the upload and photo directories. The raw database directory is not backed up.
  - OpenCloud: the user-files tree, data and config directories are copied live. restic preserves the `user.oc.*` extended attributes through OrbStack's file sharing, which OpenCloud needs to recognise files; a test in this module guards the round trip.
- **One snapshot per run, one metrics file per task.** The sender and the prune job share one shell function so both emit the same series, labelled by task. A failed run keeps the previous last-success time, so staleness alerts keep counting from the last good run.
- **Dumps are staged on the internal disk,** not the backup volume: the job writes them from the host, where the external volume is off limits. The staging directory belongs to the primary user because OrbStack mounts host paths as that user.
- **Per-host sops files.** The sender holds the repository password and the REST password; the receiver holds the htpasswd hash and the repository password (needed for prune and check).

## Rejected Alternatives

- **Granting the Nix binaries TCC access, or moving the jobs to user launch agents.** A grant to a bare binary is keyed to its path and code hash, both of which change on every rebuild, and granting needs a GUI click these headless hosts never get (see [the comin design](../comin/design.md)). A launch agent in the auto-logged-in session is denied the same way as a root daemon.
- **Running only the sender in a container.** The receiver's volume is external too, so the native rest-server and prune would hit the same denial.
- **A second, non-append-only rest-server on loopback for prune.** Same result as pruning the directory directly, with one more daemon and port.
- **Caddy `basic_auth`.** See above.
- **A Pocket ID sidecar container with `sqlite3`.** `pocket-id export` is the application's own consistent export and needs no extra image.
- **Replicating the writer's volumes (rsync, ZFS-style sync) to the standby.** Copies corruption and deletions at once, and gives no history.

## Constraints

- **OrbStack must be running** on both hosts. The rest-server job waits for its socket; the daily backup and the weekly prune fail and show up in their metrics instead of waiting.
- **Root-only host files reach containers through the environment, never a bind mount.** OrbStack's mount helper runs as the primary user, so it cannot read root-only files such as the sops secrets or Caddy's CA, and it does not follow `/run`. The root launchd job reads the file and exports it: a value such as a secret is passed as an environment variable, and a whole file goes through a top-level compose `configs:` entry with `environment:`, mounted at the target path, as Forgejo does for Caddy's CA ([options.nix](../forgejo/options.nix), [compose.yaml](../forgejo/compose.yaml)). An unset variable makes `docker compose up` fail, while `docker compose exec` still works; an empty one leaves no file at the target.
- **Gatekeeper can hold the exec of a Nix-store binary for hours.** On 2026-12-27 `syspolicyd` held the job's Nix bash for over two hours and the run then stopped at a Nix `unzip`. launchd does not start the job again while a run is still alive, so the backup job has a deadline that records the failure, and it uses the platform `unzip` and `gzip`. Its own interpreter and the docker CLI are still Nix binaries, and a hold on the interpreter happens before the deadline is armed; only `ResticBackupStale` covers that.
- **The receiver can decrypt the repository.** Prune needs the repository password on `mac-mini-m4`. Compromise of the receiver exposes backup contents but still cannot be used to rewrite the writer. Moving prune to a third machine would remove this at the cost of an admin credential that can delete.
- **OpenCloud data is not crash-consistent.** Its embedded stores are copied while the service runs. Restoring it may need OpenCloud's own consistency repair; stopping the container during the backup window is the upgrade if that proves necessary.
- **restic exit code 3** (snapshot written, some files unreadable) counts as failure, so chronic unreadable files stay visible instead of being normalised.
- **Schedule order matters:** Forgejo dumps at 03:00, the backup runs at 04:30, the prune runs Sundays at 06:00 and waits for the repository lock if a long backup still holds it.
- **The sender user name equals the sender's host name** on both hosts; nothing checks this across hosts because each host evaluates independently.

## Standby Transition

On `mac-mini-m4`, OpenCloud, Immich and Pocket ID were independent read-write instances, each with its own data and its own identity provider. Leaving them running next to the writer's copies is the split-brain this design prevents, so the host now sets them to disabled.

- **Nothing is deleted.** Data directories on the KIOXIA volume, the Pocket ID Docker volume and the Pocket ID key file stay in place. Re-enabling the three options restores the previous behaviour.
- **Data that exists only on `mac-mini-m4` becomes unavailable** while disabled. Confirm before deploying that nothing in those instances is missing from `mac-mini-m4-pro`, or copy it over first.
- **Disabling does not stop running containers.** nix-darwin removes the launchd jobs, but compose files with `restart: always` bring containers back after a Docker restart. After the deploy, run `docker compose -p <project> down` (without `-v`) on `mac-mini-m4` for the `opencloud`, `immich` and `pocket-id` projects.
- **Restoring never targets the old data.** Restore a snapshot into a new directory on the volume, then point the re-enabled services at it. Pocket ID restores with `pocket-id import` plus the saved key file, Immich by loading the `pg_dumpall` file into a fresh database container.
- **Promotion** is: restore, enable the services on `mac-mini-m4`, disable them on `mac-mini-m4-pro`, deploy both. The order prevents two writers.
