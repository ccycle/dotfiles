# comin Design

## Purpose

Pull-based GitOps for every host profile that sets
`services.comin.enable`. A comin launchd daemon polls this repo's
remotes and auto-deploys `darwinConfigurations.<hostname>` on push to
`main`, replacing manual `darwin-rebuild switch` on those hosts.

## Remote ordering and the self-hosting loop

`services.comin.remotes` is ordered Forgejo-first, GitHub-second.
Forgejo (`modules/forgejo`) is itself managed by this repo, so a
Forgejo-only remote would be a single point of failure with a
self-hosting loop: if a bad commit breaks Forgejo, comin could never
fetch the fix that repairs it. The GitHub remote breaks that loop -
comin still has a path to a working commit even if Forgejo is down.
A local bare-path remote (comin's own "iterate faster" howto) was
rejected: it adds attack surface (a local remote comin trusts
implicitly) for a benefit (faster local iteration) this deployment
doesn't need.

## Auth: anonymous HTTPS, not SSH deploy keys or tokens

The original plan was SSH deploy keys, matching this repo's existing
SSH-based tooling. That doesn't work here:

- comin's fetcher (`internal/repository/git.go`) only attaches SSH
  `PublicKeys` auth when using go-git's SSH transport, which requires
  an `ssh://`/`git@`-style remote URL. Both remotes are `https://`
  (see `git remote -v`), so SSH deploy keys have no transport to
  attach to.
- Even switching remote URLs to SSH doesn't work for Forgejo: its SSH
  port is loopback-bound only (`127.0.0.1:2223`, see
  [modules/forgejo/compose.yaml](../forgejo/compose.yaml) and [modules/forgejo/design.md](../forgejo/design.md)) -
  a deliberate security choice, not something this task should
  reverse. `mac-mini-m4` (a different physical host) can't reach it
  over Tailscale regardless of remote URL scheme.

Both repos are publicly readable, so both remotes fetch over HTTPS
anonymously. Read-only access tokens were the next plan and were
rejected after they shipped as sops placeholders: comin then failed
every fetch with "authentication required", and no deployment
happened until someone read the log. A token adds a secret to rotate
but protects nothing here: fetch auth only gates reading public code.
Trust comes from commit-signature verification -
`sshAllowedSignersPath` verifies the commit object itself after fetch,
independent of which transport moved the bytes.

Non-goal: private repos. Making either repo private requires
reintroducing per-remote tokens.

## Commit signature verification

Required and SSH-based (`services.comin.sshAllowedSignersPath`),
reusing the repo's existing SSH commit-signing setup (`gpg.format=ssh`
in `modules/git/gitconfig`) rather than a second trust root. Necessary
because this is unattended pull-and-switch with no human in the loop:
a compromise of either git host, or a rollback after `/var/lib/comin`
loss (comin only remembers the last deployed commit there - see
comin's own howtos.md), would otherwise auto-deploy silently.
[modules/comin/darwin.nix](darwin.nix) copies the signing public key content into
`/etc/comin/allowed_signers` (system-readable) rather than pointing at
the user's home-manager-deployed `~/.config/git/allowed_signers`,
since comin runs as a root launchd daemon outside any user session.

## The `.local/storage` / `.local/user` constraint

comin evaluates the flake via `git+file://<repo>?rev=<sha>` - a
content-addressed fetch from git history at that commit, not a
read of the working tree. Gitignored files (`.local/storage`,
`.local/user`, etc., which `scripts/darwin-rebuild.sh` used to
inject via `--override-input`) are therefore invisible to comin no
matter what exists on disk beside its clone. Confirmed empirically:
`nix eval` against `darwinConfigurations.mac-mini-m4{,-pro}` with no
overrides (comin's exact invocation - see `internal/executor/utils.go`,
which hardcodes `--extra-experimental-features "flakes nix-command"
--accept-flake-config` and nothing else) fails on the
`custom.storage.volumes.*` and `username` assertions that `.local/*`
normally satisfies.

Confirmed there is no configuration-level substitute for
`--override-input`/`--impure` here: comin's own Go source and Nix
module options expose no extra-nix-args option; `nix.conf` has no
`override-input`-equivalent setting at all; `NIX_CONFIG="pure-eval =
false"` in comin's daemon environment does not lift the `--impure`-only
restriction on absolute-path reads (tested directly); and the flake
registry mechanism doesn't apply to `path:`-type inputs resolved
relative to the flake's own source tree (confirmed via `flake.lock`,
which locks each of `storage-config`/`user-config`/`dotfiles-config` to
that literal relative path, not a content hash - there is nothing for a
registry to redirect). A `builtins.fetchGit` call embedded in a git
submodule was also considered (comin's `submodules` option merely adds
`?submodules=1` to the flake URL, delegating the actual fetch to Nix's
own git fetcher - not comin-specific auth) but rejected: it carries the
same rev-bump cost as the mechanism below, while adding a mandatory
manual `git submodule update --init` step for every human-run switch
too.

### Chosen mechanism: direct commit

All profiles share the anonymous username `ccycle` (hardcoded in
`mkSpecialArgs` in `flake.nix`). Per-host values
(`custom.storage.volumes`, `custom.dotfiles.dir`) are committed
directly in each host's `darwin.nix` via `lib.mkDefault`. The former
`.local/*` override-input mechanism (`user-config`, `storage-config`,
`dotfiles-config`, and later `obsidian-vault-config`) has been removed —
comin's pure evaluation cannot see gitignored files, and unifying the
username across all machines eliminates the need for per-machine identity
overrides. `verify-change` rejects any reintroduced `--override-input`.

A private `builtins.fetchGit`-based repo was evaluated and rejected:
it carried a rev-pinning cost on every value change, forced a
two-stage bootstrap (token provisioning before host evaluation), and
added a `private`-profile sops recipient dependency — all to hide
infrastructure topology (username, drive labels) that is not secret.

## Bootstrap

The first `services.comin.enable = true` deploy still goes through
manual `sudo darwin-rebuild switch` (chicken-and-egg: comin itself
ships via a rebuild). comin takes over polling after that. The
`darwin-rebuild` app/Justfile recipe stays for this one-time
bootstrap and for applying a change before it is pushed.

## Skip the deprecated `activate-user`

comin's Darwin deploy runs `activate-user` and then `activate`.
Since nix-darwin made user activation part of `activate`,
`activate-user` is a stub marked `# nix-darwin: deprecated` that does
nothing but print a deprecation warning, and nix-darwin advises
deployment tools to skip it.
Under comin's launchd `PATH` (nix, git, openssh only) the stub also
fails to find `grep` on its upgrade check, which exits 0 and logs
`grep: command not found` on every deploy.
[skip-activate-user.patch](skip-activate-user.patch) removes the call
from comin.
Adding `grep` to the daemon `PATH` was rejected: the stub would still
do nothing, and print a longer deprecation warning instead.
The patch can go once upstream comin stops calling `activate-user`.

## Keep the newest generation through a preempted eval or build

When a new commit arrives while comin is still evaluating or building
the previous one, the preempted job's completion garbage-collects the
generation just created for the new commit.
comin then logs `store: no generation with uuid ... has been found` and
deploys nothing until another commit lands or comin restarts.
The Forgejo and GitHub remotes make this likely after each self-restart,
when they report different heads in the same second
([nlewo/comin#224](https://github.com/nlewo/comin/issues/224)).
[generation-gc-race.patch](generation-gc-race.patch) backports
[nlewo/comin#236](https://github.com/nlewo/comin/pull/236) to the pinned
revision.
Dropping the GitHub remote was rejected: it would bring back the
self-hosting loop, and a single remote still hits the race when a
commit lands during a build.
The patch can go once upstream comin merges #236.

## GRPC socket group `admin`

comin's CLI (`comin status`, `comin deployment submit-latest`) talks to the daemon over `/run/comin-grpc.sock`.
Upstream chowns that socket to `services.comin.grpc.unix_socket_group`, which defaults to `users`, a group macOS does not have.
The lookup fails, comin logs `failed to lookup group users` and never serves GRPC, so every CLI call fails while deployments keep working.
The socket group is `admin`: those users can already `sudo`, so the socket gives them no new power.
Rejected: `staff`, which would let every local account trigger deployments.
Rejected: an empty group (no chown), which leaves the socket to root and puts `sudo` back in front of every CLI call.

## Keep `/nix/var/nix/profiles/system` on the deployed generation

comin records each deployment in its own profile, `system-profiles/comin`, and leaves `/nix/var/nix/profiles/system` on the last manual `darwin-rebuild switch`.
nix-darwin's `org.nixos.activate-system` daemon reads that system profile, links its `/etc` and points `/run/current-system` at it, both at boot and whenever its plist changes, and the plist changes whenever a file is added to or removed from `/etc`.
On 2026-11-29 the deploy that added `/etc/caddy/sites/ntfy.caddy` reloaded that daemon at 10:35:30, which put `/etc` back to the 2026-11-28 generation just before Caddy restarted, so Caddy came up without the ntfy site and nothing restarted it until a manual kickstart.
The `preActivation` script in [darwin.nix](darwin.nix) points the system profile at the generation being activated, before `/etc` and launchd are set up, so the daemon re-applies the same generation.
It also makes the generation that a reboot or `darwin-rebuild --rollback` starts from the one comin last deployed.
Rejected: a check comparing `/etc/caddy/sites` with the hostnames Caddy serves. It would catch only Caddy, while every other `/etc` file added in the same deploy was reverted too.

## No `/Applications/Nix Apps` on comin hosts

nix-darwin aborts activation unless it can write into every bundle in
`/Applications/Nix Apps` (`ensureAppManagement` in nix-darwin's
`modules/system/applications.nix`).
The bundles there are vendor-notarized brew-nix casks, so macOS gates
that write behind the App Management TCC permission.
comin is a system launchd daemon outside any GUI session, so every
deploy failed with "permission denied when trying to update apps over
SSH", even with nobody on SSH.
[darwin.nix](darwin.nix) therefore replaces `system.build.applications`
with an empty tree on every host that enables comin.
Packages stay in `environment.systemPackages`, so their CLIs and the
services that launch a bundle from its `/nix/store` path keep working;
only the copies in `/Applications` go away.

Rejected: granting App Management or Full Disk Access to comin.
TCC keys a grant for a bare binary to its path and its ad-hoc cdhash,
so it would have to be re-granted from a GUI session on every comin
rebuild, and comin's makeWrapper script would put the grant on a
shared Nix bash that every script using it inherits.
Rejected: moving the apps to Homebrew casks, which leaves `brew` to
modify notarized bundles from the same daemon context and most likely
meets the same App Management gate (untested).

The bundles already in `/Applications/Nix Apps` still trip the check
before activation can remove them, so a host needs one
`darwin-rebuild switch` from a GUI session after this lands.

## Manual rebuilds stay until the next commit on `main`

comin decides whether to deploy by comparing the new generation's out path with the one it deployed last (`IsAlreadyDeployed` in comin's `internal/deployer/deployer.go`), never with the running system.
A manual `darwin-rebuild switch` from a worktree therefore stays active until comin builds a commit whose out path differs from its last deployment; restarting comin does not help, because the last deployment is reloaded from its store.
Before `system.configurationRevision` was set from `self.rev` in the root [darwin.nix](../../darwin.nix), a commit that changed nothing in the system closure kept the old out path, so on 2026-11-30 comin skipped two new commits of `main` and left a 03:20 worktree generation running for over an hour.
Now every commit has its own out path, so the next push to `main` replaces a manual generation.
When nothing will be pushed, `comin deployment submit-latest` redeploys comin's last generation (see the [darwin-rebuild skill](../../.agents/skills/darwin-rebuild/SKILL.md)).
Rejected: patching `IsAlreadyDeployed` to also compare with `/run/current-system`.
comin calls it only after building a newly fetched commit, which now always has a new out path, so the patch would change nothing.

## Reload comin's own plist after the deployment, from another job

When a deployed commit changes comin's own launchd plist (store paths in its `PATH`, the `comin.yaml` hash; any nixpkgs bump does this), nix-darwin's `launchdActivation` runs `launchctl unload` on it from inside the activation.
The activation is a child of comin, in comin's launchd job, so the unload kills it together with comin before it reaches `launchctl load`: activation is cut off and comin stays unloaded.
Seen 2026-11-27 (down about 15 hours) and 2026-11-28 after commit 641eec6; only the `ScrapeTargetDown` alert on job `comin` showed it.
Reproduced with a throwaway user launchd job whose own child runs unload, then load: the child dies at the unload and the job stays unloaded.

The reload therefore runs after the deployment and outside comin's job:

1. [defer-reload.sh](defer-reload.sh), run from `preActivation`, checks that the activation runs in comin's process tree (comin's pid from `launchctl print` is one of its ancestors).
   It then copies the new plist into `/Library/LaunchDaemons` before nix-darwin compares it, so nix-darwin sees no change and leaves comin running, and it creates `/var/run/comin-reload-pending`.
2. comin runs its `postDeploymentCommand` after it has recorded the deployment, whether or not activation succeeded; that command kickstarts `org.nixos.comin-reload`.
3. That daemon, a launchd job of its own that comin's bootout cannot kill, runs [reload.sh](reload.sh): when the marker exists, it boots comin out and bootstraps it from the new plist, retrying the bootstrap because one issued right after a bootout can fail while launchd is still tearing the job down.

The ancestry check is what limits the deferral to activations run by a comin that will run that post-deployment command.
A manual `darwin-rebuild switch` is not a descendant of comin and keeps nix-darwin's synchronous reload, which is safe there because the rebuild does not run inside comin's job.
The marker lives in `/var/run`, so a reboot, which starts comin from the plist on disk anyway, clears it.
[self-reload.test.sh](self-reload.test.sh) covers both scripts with a fake `launchctl`.

Rejected: marking comin's activations with an environment variable on comin's job.
nix-darwin's `activate` starts with `#!/usr/bin/env -i`, so the variable never reaches `preActivation`; the deferral never fired and every self-update from 2026-12-12 to 2026-12-22 left comin unloaded.

The deploy that introduces this mechanism still runs under a comin started from the old plist, without the variable or the post-deployment command, so it unloads comin once more; recover it as the [service-ops skill](../../.agents/skills/service-ops/SKILL.md) describes.
If `org.nixos.comin-reload` fails, comin stays on its old definition, or unloaded if the bootstrap failed; `/var/log/comin-reload.log` shows why.

Rejected: `AbandonProcessGroup` on comin's job.
The activation would survive the unload, but `launchctl load` then starts a new comin while the old activation still runs, and that comin redeploys the unrecorded generation in parallel; the old activation also loses its stdout pipe to the dead comin and dies on its next write.
Rejected: comin's own `needToRestartComin` exit.
It compares `launchctl print` output before and after activation and exits so launchd restarts it, but launchd restarts a job from the definition it loaded, not from the plist on disk, so a restart never picks up the new plist.
Rejected: having the post-deployment command reload comin itself.
It runs inside comin's job, so the bootout kills it before the bootstrap, the same failure as before.
