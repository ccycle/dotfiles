---
name: update-claude-code
description: Bump the nix-claude-code flake input (Claude Code) to the latest upstream revision, verify the claude package builds, and open a PR. Use when asked to update, bump, or check for a new Claude Code version.
---

# Update Claude Code

## Overview

Claude Code comes from the `nix-claude-code` flake input in [flake.nix](../../../flake.nix), consumed in
[modules/claude/home.nix](../../../modules/claude/home.nix) as `packages.default` (the latest version upstream ships in its `versions/` directory).
The input tracks the default branch, so the pinned version is whatever [flake.lock](../../../flake.lock) records.

## Workflow

1. Detect and report (read-only; never touches `flake.lock`):
   ```bash
   .agents/skills/update-claude-code/scripts/detect.sh
   ```
   `status=up-to-date` ends the run. On `update-available`, report the rev and version change and ask the user whether to bump.
2. Work in a fresh worktree on a new branch, never on main (comin deploys main).
3. Bump only this input:
   ```bash
   nix flake lock --update-input nix-claude-code
   ```
4. Verify the package still builds on the host platform:
   ```bash
   nix build --dry-run ".#darwinConfigurations.bootstrap.aarch64-darwin.system"
   ```
   On failure, keep the branch, report the error, and stop.
5. Commit with `smart-commit`, open the PR with `forgejo-create-pr`; CI `verify.yaml` re-checks.

## Do not

- Do not edit `flake.lock` by hand or run a bare `nix flake update`.
- Do not use `--override-input`; comin deploys the committed flake as-is.
