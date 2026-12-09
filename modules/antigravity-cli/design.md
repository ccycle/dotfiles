# antigravity-cli

## settings.json is merged, not symlinked

`agy` rewrites `~/.gemini/antigravity-cli/settings.json` through a temp file and rename on every startup (measured 2026-12-08 in a throwaway `HOME`: a symlinked file became a regular 0600 file with the same content, reformatted, and the link target was never written). Any symlink, store-backed or out-of-store, is therefore gone after the first `agy` run, and the next home-manager switch would rename the regular file away (see [home-manager-backup](../home-manager-backup/design.md)) and relink the baseline, discarding every key only `agy` wrote.

The tracked [settings.json](settings.json) is a baseline merged into the live file at activation by [merge-settings.sh](merge-settings.sh): declared keys win, keys only `agy` wrote survive, and `trustedWorkspaces` is the union of both.

Rejected:

- `force = true` on the symlink: stops the abort but the link is still replaced on every `agy` start, and runtime changes are discarded on each switch.
- Pointing `agy` elsewhere: `--settings` is per-session and never saved. The only path-like variable found in the binary is `ANTIGRAVITY_CONFIG_REL_DIR`, and moving the directory does not change that the writer replaces whatever file it writes.
- A `verify-change` check: the breakage happens on the live machine, not in the repo, so nothing in the repo can detect it.

Unlike pi, whose settings write went through a symlink before its migration to activation merge, `agy` cannot use a live-edit symlink workflow.

## Herdr worktrees are trusted via a PATH wrapper, not `trustedWorkspaces`

`agy`'s `trustedWorkspaces` setting matches only the exact canonical working directory (measured 2026-12-10 in isolated `HOME` runs against `agy` 1.5.27: parent paths like `~/.herdr/worktrees` and `~/.herdr/worktrees/dotfiles`, as well as globs `*` and `**`, still trigger the "Do you trust the contents of this project?" prompt; starting in a subdirectory of a trusted git worktree also prompts unless that subdirectory itself is listed).

[agy-wrapper.sh](agy-wrapper.sh) is installed ahead of `~/.local/bin/agy` on `PATH` and injects `--settings '{"trustedWorkspaces":["<canonical_cwd>"]}'` whenever `agy` starts under `~/.herdr/worktrees/` (unless the caller already passed `--settings`). Verified in isolated `HOME` runs: `--settings` overlays only the specified keys onto `~/.gemini/antigravity-cli/settings.json`, preserves `model` and `permissions`, suppresses the trust prompt, and never writes ephemeral worktree paths to `settings.json`.

Rejected:

- Appending each worktree path to `~/.gemini/antigravity-cli/settings.json` from `herdr-worktree/scripts/dispatch.sh`: only covers dispatched sessions (manual `agy` in a worktree still prompts) and leaks deleted worktree paths into `settings.json`.
- Adding `~/.herdr/worktrees` to `trustedWorkspaces`: does not trust child directories.
