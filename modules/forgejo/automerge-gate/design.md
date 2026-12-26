# Automerge Gate Design

## Purpose

Remove the human approval step for low-risk PRs (monitoring rules and dashboards, collector configs, tests, benchmarks: "Lane A") while every other PR ("Lane B": UX, keybinds, auth, ACLs, secrets, deploy and CI trust roots, and this gate itself) still waits for a human.
`main` accepts only SSH-signed, fast-forward commits that comin verifies, so unattended merging and unattended rollback both need a signing identity of their own.
This module is that identity: a host daemon that re-checks every PR itself and, in enforce mode, signs and pushes with a bot key.

## Non-Goals

- Merging or reverting anything Lane B. A revert can weaken security as easily as a change can (reverting an ACL tightening), so revert uses the same lane test as merge.
- Deciding when to roll back. The health gate that calls the revert command is a later phase; this module only provides the signed revert.
- Reading PR labels, titles, or agent reports to decide a lane. Only draft status is honoured, and only to skip.
- Letting an LLM decide Lane A. The optional hook can only keep Lane A or escalate to Lane B.

## Why This Structure

- The classifier is deterministic: a denylist that always wins, then an allowlist, and every other path is Lane B. A new directory therefore starts as human-reviewed and has to be added to the allowlist on purpose.
  It reads paths from `git diff --no-renames`, so a rename out of a denylisted directory still lists the old path, and it treats any git-quoted path (newline or unusual bytes) as Lane B.
- The daemon runs the copy of the classifier deployed in the Nix store, never the one in the PR's tree, and the gate's own directory is on the denylist. A PR can neither weaken the rules that judge it nor merge a weaker version unattended.
- The gate trusts nothing a PR or agent says. Each run it lists open PRs, fetches the PR ref, drops the PR if the fetched head differs from the API's head SHA, and classifies and checks CI on that exact SHA.
- `main` only ever receives a SHA whose required checks passed. When a Lane A PR is green and already fast-forwardable with every commit verifying against comin's `allowed_signers`, the gate pushes that SHA to `main`.
  Otherwise it rebases the PR onto `main`, re-signs every commit as the bot (authors are kept), and force-pushes the PR branch with a lease on the SHA it checked. CI then runs on the new SHA, and a later run merges it. The cost is one extra CI cycle per stale PR.
- One merge per run. After a merge every other open PR is stale, and the next run rebases them one at a time instead of racing pushes to `main`.
- It is a child of the Forgejo module because it talks to Forgejo over the loopback port, as Forgejo's own bootstrap daemons do. This avoids depending on the internal Caddy CA, which Nix's git does not trust without extra config. It also depends on comin, whose `allowed_signers` file defines which signatures `main` accepts.
- Dry-run needs no secrets. The repository and its API are readable anonymously, so dry-run can be enabled first to review decisions in the log and the decision counter before the bot exists.

## Security Boundary

The bot key and token are sops-nix secrets owned by root, and the daemon runs as root. The intended boundary is that coding agents, which run as the login user, cannot read them.

That boundary does not hold yet on hosts where the login user has `NOPASSWD` sudo rules. With `sudo launchctl`, `sudo nix`, and `sudo darwin-rebuild` allowed without a password, an agent can run arbitrary code as root (for example `launchctl submit` with any program) and read the key. Enforce mode therefore refuses to evaluate while any `NOPASSWD` rule exists.
Closing this gap means one of two things. The agent workflows that rely on `sudo -n launchctl` (see the service-ops skill) can move to a narrower mechanism, such as a root-owned wrapper allowing only `kickstart`/`print` of this repo's labels. Or agents can run as a separate user with no sudo.

Agents already sign commits with the login user's key and can read the [agent Forgejo token](../../agents/credentials/design.md). The bot therefore adds no capability that agents lack today. It adds a separate, auditable identity for unattended pushes to `main` and a policy that agents cannot change unattended.

## Rejected Alternatives

- Forgejo Actions secrets with a merge workflow. The runner executes jobs directly on the host, and any PR can change a workflow, so an agent-written workflow could print the bot key. A secret any PR's code can reach is not isolated from agents.
- Forgejo's merge API. Its server-side rebase drops commit signatures, which comin refuses, and the fast-forward merge would still need the commits signed by an allowed key first. Pushing the verified SHA directly is simpler and leaves nothing for the server to rewrite.
- Re-signing every PR unconditionally. Agent commits signed with the user's key already pass comin, and re-signing changes the SHA, which forces a second CI run that adds no assurance.
- An LLM as the primary classifier. Its output is not reproducible and can be steered by the diff it reads. It is allowed only as a hook that can escalate.
- Reverting any commit on request. Revert is limited to single-parent Lane A commits already on `main`, for the reason given under Non-Goals.

## Constraints

- Not yet verified against Forgejo: that pushing a PR's head SHA to `main` marks the PR as merged, and that branch protection lets the bot push directly. Dry-run was run against the live instance, and enforce mode only against a local bare repository in the tests.
- Branch protection on `main` is GUI-managed (see [the host module](../../mac-mini-m4-pro/darwin.nix)), so the bot's push permission is a manual step below.

## One-Time Bootstrap (before enforce mode)

1. Remove the `NOPASSWD` sudo rules or move agents to a separate user (see Security Boundary). The enforce assertion names this until it is done.
2. In Forgejo as an admin, create the user `automerge-bot` with its own email and give it write access to the repository. In the `main` branch protection, add it to the push allowlist.
3. Generate the key on the host: `ssh-keygen -t ed25519 -N '' -C automerge-bot -f /tmp/automerge-bot` (no passphrase; the daemon has no TTY).
4. Add `/tmp/automerge-bot.pub` to the bot account as an SSH key and verify it for signing (Settings > SSH / GPG Keys > Verify), so "Require signed commits" accepts its commits.
5. Add a line for the bot's email and public key to comin's `allowed_signers` in [the comin module](../../comin/darwin.nix), so comin deploys bot-signed commits.
6. As the bot, create an access token with repository read/write scope.
7. Create this directory's `secrets.yaml` with the [credentials-manager skill](../../../.agents/skills/credentials-manager/SKILL.md) (`sops-with-rbw`), holding `automerge_bot_signing_key` (the private key file's contents) and `automerge_bot_forgejo_token`. Delete the files in `/tmp`.
8. In the host module, set the module's options with `mode = "enforce"`, the bot email, the loopback Forgejo URL, and the CI contexts that branch protection requires.
