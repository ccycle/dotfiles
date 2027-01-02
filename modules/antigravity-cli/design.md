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

## The sandbox gets Nix paths through `--add-dir`

`agy`'s terminal sandbox (`sandbox-exec`, enabled by `--sandbox` or `enableTerminalSandbox`) can read only the workspace directories. `agy` resolves the shell by looking `zsh` up on `PATH`, not from `$SHELL` or the login shell (measured 2026-12-11 against 1.5.28: with `/bin` first on `PATH` the sandboxed shell was `/bin/zsh`; with the normal `PATH` it was `/etc/profiles/per-user/ccycle/bin/zsh` while `$SHELL` was `/bin/zsh`). That symlink resolves into `/nix/store`, where the kernel log showed `sandbox-exec deny(1) file-read-metadata /nix/store/…-etc/etc/profiles/per-user/ccycle`, so every sandboxed `run_command` exited 71 before running anything. `/run` (and therefore `/run/current-system/sw/bin`, which holds `nix`) was also denied.

[agy-wrapper.sh](agy-wrapper.sh) therefore always passes `--add-dir /nix/store --add-dir /run/current-system`. Measured with these flags: the Nix `zsh`, `rg` and `nix` all run sandboxed, `/private/var/run` stays unreadable, writes to `/nix/store` still fail on file permissions, and the extra directories showed no sign of indexing (they appear in a single `workspaceDirs` log line, and a print-mode run took 7.8 s). The cost is that the model sees `/nix/store` as a workspace directory.

Not covered, still sandbox-denied: `$ZDOTDIR/.zshenv` and other home-manager files under `~/.config`, `git`'s global config, and `$TMPDIR`. Commands that need those still require `BypassSandbox: true`.

Rejected:

- A shim directory with only `zsh -> /bin/zsh` first on `PATH`: the shell starts, but every Nix tool (`rg` failed with `operation not permitted`) stays unreachable in the sandbox.
- A settings key: `additionalDirectories` and `additionalRoots` are rejected as unknown top-level `--settings` keys, and `permissions.*` accepts any key without effect. `allowNonWorkspaceAccess` exists but opens everything outside the workspace.
- `--add-dir /run`: `/run` is a symlink to `/private/var/run`, which holds daemon sockets; `/run/current-system` alone suffices.

## Herdr guards run through an adapter, not a port

The Claude Code PreToolUse guards that keep the herdr `top` workspace and the main checkout read-only (see [herdr](../herdr/design.md#top-workspace)) also guard `agy`. [agent-pre-tool-use](../claude/hooks/src/bin/agent-pre-tool-use.rs) translates an `agy` `PreToolUse` payload into the Claude payload shape, runs the unchanged Claude guard binaries, and translates a deny back. The lexical command and path inspection therefore exists once, and a fix to a guard reaches every agent. pi and opencode use the same adapter: their shims wrap a tool call in the `agy` payload envelope and name their agent, so only the tool table differs per agent.

The hook's group in `~/.gemini/config/hooks.json` matches every tool, so the adapter, not a matcher regex, decides which tools are file-changing. File tool names and argument shapes vary with the model behind `agy` (measured 2026-12-10 against 1.5.28: `write_file`, `edit_file` and `run_command` with the default model, while the binary also names `write_to_file`, `replace_file_content`, `apply_patch` and others). A file tool whose arguments carry no recognizable path is treated as writing into the session directory, so an unknown shape is refused in the guarded places instead of slipping through.

`hooks.json` is merged, not linked: the activation script replaces only the guard's own top-level key and keeps the rest. `herdr integration install antigravity-cli` rewrites the file but keeps keys other than `"herdr"` (measured against herdr 0.9.5), so the two writers coexist in either order without owning the file.

Limitations compared with Claude Code:

- User `hooks.json` hooks fail open: when the adapter cannot start or exceeds its timeout, `agy` runs the call. Errors the adapter itself catches (malformed payload, a failing guard) become a deny.
- `send_command_input` text sent to an already-running process is not inspected, the same class of gap as code run through an interpreter.

Rejected:

- A second implementation of the guards for `agy`'s payload: two copies of the shell-lexing rules would drift.
- A matcher regex listing the file tools: it would be a second copy of the tool list, and a missed tool would bypass the guard silently.
- Symlinking `hooks.json`: herdr rewrites the file on install, and the user's own hook groups would be lost.
