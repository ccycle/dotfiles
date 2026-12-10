# Herdr Workspace Contents Design

## Purpose

Attach a per-workspace link collection, one-line summary, and optional Markdown note to every Herdr workspace and git worktree, so users can jump from a workspace to its PR/issue/report (`prefix+u`) and reverse-lookup which workspace owns a URL or reference (`prefix+shift+u`).

## Non-Goals

- Replacing the server-wide scratchpad ([config.toml](../config.toml) `prefix+m`) or the Obsidian zettelkasten vault.
- Scraping arbitrary URLs from agent terminal output; only explicit CLI writes and deterministic workflow boundaries add links so reverse lookup stays high-signal.
- Running a background sync daemon; PR sync runs on demand with a per-entry TTL cache (`PR_SYNC_TTL_SECONDS`).

## Why This Structure

- **One JSON file per workspace key in XDG state:** Concurrent agents across dozens of worktrees never contend on a shared index file, and `git status` stays clean. Per-entry locking (`fcntl.flock`) serializes simultaneous writes within the same workspace.
- **Keyed by `(repo_key, branch)` instead of `workspace_id`:** Herdr reassigns `workspace_id` when a worktree is closed and reopened, and different repositories can reuse branch names. Non-git workspaces fall back to their workspace label.
- **URL normalization alongside raw URL:** Stripping fragments and Forgejo/GitHub PR subpaths (`/files`, `/commits`, `/checks`, `/timeline`) lets reverse lookup match a pasted sub-tab URL against the canonical PR entry.
- **Dynamic lifecycle classification:** Entries are kept after worktree removal and classified at query time as `open`, `closed_worktree`, or `removed` by cross-referencing `herdr workspace list` and disk existence, avoiding brittle cleanup hooks while keeping historical reverse lookup available with `--archived`.
- **`/usr/bin/curl` for internal Forgejo API queries:** On macOS, Nix `python3` OpenSSL does not consult the System Keychain where the internal Caddy root CA is trusted, whereas `/usr/bin/curl` (SecureTransport) does.
- **Metadata tokens as a display cache:** `herdr workspace report-metadata` populates `$links_ref` in `[ui.sidebar.spaces]` ([config.toml](../config.toml)), while the JSON files remain the durable source of truth across server restarts.
- **Workspace ID before `--source` in `report-metadata`:** On herdr 0.9.5, `--help` documents `report-metadata [OPTIONS] --source <ID> <WORKSPACE_ID>`, but that order fails with `unknown option: <source>` (exit 2); only `report-metadata <WORKSPACE_ID> --source <ID> ...` parses. Keep the positional first even if the help text suggests otherwise; the `report-metadata w1 --source` assertion in [test_contents.py](tests/contents/scripts/test_contents.py) pins it.
- **SSH-safe link opening:** When `$SSH_CONNECTION` is unset on macOS, `Enter` invokes `open`; over SSH, `Enter` copies via OSC 52 and shows a notification while the `fzf` preview prints full URLs for client-side `Ctrl+click`.
