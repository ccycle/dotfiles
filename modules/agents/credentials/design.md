# Agent Credentials Design

## Purpose

Agents push, sign, and call forges while the user's personal Bitwarden vault is locked, without being able to reach that vault's contents.
The human keeps rbw for personal credentials and for editing sops files.

[darwin.nix](darwin.nix) installs the credentials through system-level sops-nix, owned by the user and mode 0400.
[provision.sh](provision.sh) creates the encrypted file and the signing key once; single keys are rotated with [secret-rotate.sh](../../../.agents/skills/credentials-manager/scripts/secret-rotate.sh).

## Threat Model

Any process running as the user, including a prompt-injected agent, is assumed able to read these files.

|                             | Unlocked personal vault (before) | Agent files (now)                                                                                           |
| --------------------------- | -------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| Reachable by such a process | the whole vault                  | the five agent credentials                                                                                  |
| Window                      | until the vault locks            | always                                                                                                      |
| At rest                     | encrypted vault                  | ciphertext in git; plaintext only on the ramfs `/run/secrets`; decryptable with the age key already on disk |
| Revocation                  | rotate personal credentials      | revoke agent credentials only                                                                               |

The longer window is the accepted cost of unattended work, so the limit is what each credential can do.

## Leak Countermeasures

- Scope each token to the repositories and operations agents need, give it an expiry, and keep `github` write and read-only tokens separate.
- Values reach only the process that authenticates: no exported variable in the agent's shell, no command-line argument, and each token command answers for one host.
- Claude Code's `Read` deny rules and [the screen-read hook](../../claude/hooks/block-secret-screen-reads.py) refuse the secret paths, and the Gemini shell sandbox denies them. These stop accidents, not a determined process.
- Files sit under `/run/secrets`, not in the home directory, so they are outside backups and worktrees.

## Residual Risks

- The signing key is trusted by comin, and comin deploys as root. That key plus a token that can write `main` on either remote is root on the servers; branch protection on both remotes is what stands between.
- The Forgejo token acts as the user's account, not a separate identity. A bot account would separate audit trails and permissions.
- CI jobs on the runner run as root and can read every secret on that host, these included.

## If a Credential Leaks

Revoke it at its issuer first, then rotate the key with `secret-rotate.sh`.
For the signing key, also remove the public key from Forgejo, GitHub, and the trusted signers (comin keeps trusting it until that is deployed).

## Non-Goals

- A fallback to rbw: a missing file fails and names itself.
- A broker process that hides values from the user's own processes. It is the upgrade path if the residual risks stop being acceptable.
