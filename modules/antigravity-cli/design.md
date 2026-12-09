# antigravity-cli

## settings.json is merged, not symlinked

`agy` rewrites `~/.gemini/antigravity-cli/settings.json` through a temp file and rename on every startup (measured 2026-12-08 in a throwaway `HOME`: a symlinked file became a regular 0600 file with the same content, reformatted, and the link target was never written). Any symlink, store-backed or out-of-store, is therefore gone after the first `agy` run, and the next home-manager switch would rename the regular file away (see [home-manager-backup](../home-manager-backup/design.md)) and relink the baseline, discarding every key only `agy` wrote.

The tracked [settings.json](settings.json) is a baseline merged into the live file at activation by [merge-settings.sh](merge-settings.sh): declared keys win, keys only `agy` wrote survive, and `trustedWorkspaces` is the union of both.

Rejected:

- `force = true` on the symlink: stops the abort but the link is still replaced on every `agy` start, and runtime changes are discarded on each switch.
- Pointing `agy` elsewhere: `--settings` is per-session and never saved. The only path-like variable found in the binary is `ANTIGRAVITY_CONFIG_REL_DIR`, and moving the directory does not change that the writer replaces whatever file it writes.
- A `verify-change` check: the breakage happens on the live machine, not in the repo, so nothing in the repo can detect it.

Unlike pi, whose settings write goes through the symlink (measured: `pi remove` kept the link and wrote the target), `agy` cannot use the live-edit symlink workflow.
