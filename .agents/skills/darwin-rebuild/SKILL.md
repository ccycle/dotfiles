---
name: darwin-rebuild
description: Apply Darwin system configuration by running the darwin-rebuild skill's script, which picks the profile from this machine's hostname. Use this after modifying Nix configuration files and passing verify-change checks.
---

# Darwin Rebuild

This skill applies the nix-darwin system configuration to the local machine using [scripts/darwin-rebuild.sh](scripts/darwin-rebuild.sh).

## Usage

```bash
.agents/skills/darwin-rebuild/scripts/darwin-rebuild.sh [profile]
```

Run it without a profile.
The script uses `scutil --get LocalHostName` (the same default as `darwin-rebuild switch --flake .`), resolves it to a `darwinConfigurations` entry with or without an architecture suffix, and fails with the profile list read from the flake when nothing matches.
Do not fall back to another profile on that failure; report the mismatch to the user.

Pass a profile only when the user names one.
`--help` lists the profiles the flake currently defines.
`bootstrap` matches no hostname, so it runs only when requested by name.

## When to Use

- After modifying `.nix` files and confirming `verify-change` passes
- When deploying configuration changes to the current machine

On a host with comin enabled, the generation this script switches to stays until the next commit on `main` is deployed.
To go back to comin's last deployment without pushing, run `comin deployment submit-latest` (no sudo; why comin does not revert on its own is in the [comin design](../../../modules/comin/design.md)).

Already-running shells keep stale home-manager session variables because `__HM_SESS_VARS_SOURCED` is exported once per process tree. When a deployed env var change appears unapplied in an existing shell, compare it against `/etc/profiles/per-user/$USER/etc/profile.d/hm-session-vars.sh` and reload with `unset __HM_SESS_VARS_SOURCED; exec zsh -l`.

## Prerequisites

- Run `check.sh --no-build` first (see the example); the switch itself does the build
- The script needs no sudo password: `sudo -H nix ...` matches the NOPASSWD rule in [modules/system/darwin.nix](../../../modules/system/darwin.nix).
  Run it directly.
  Do not probe with `sudo -n true` — that command is not covered by the rule, so it fails without a cached sudo credential even though the script would pass.
- Secrets must be properly configured (sops-nix) before running `bootstrap`

## Example

```bash
.agents/skills/verify-change/scripts/check.sh --no-build
.agents/skills/darwin-rebuild/scripts/darwin-rebuild.sh
```
