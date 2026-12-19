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
- **Metadata tokens as a display cache:** `herdr workspace report-metadata` populates the sidebar tokens in `[ui.sidebar.spaces]` ([config.toml](../config.toml)), while the JSON files remain the durable source of truth across server restarts.
- **PR state as the badge's color, not a glyph:** herdr 0.9.5 styles a token per occurrence in the config, not per value, and does not render ANSI escapes inside a token value. So the badge is reported under one token per PR state (`pr_draft`, `pr_open`, `pr_merged`, `pr_closed`), each with a fixed GitHub-like color in the config, and every other badge token is cleared; a cleared token draws nothing, separator included. `links_ref` carries the badge when no PR state is known (issue, note, or a PR not yet synced).
- **Badge leads the second row:** On the first row the badge came after the workspace name, and in the default sidebar width both were cut (`dem… · PR#…`). The second row starts with the badge so the PR number stays whole; the branch after it absorbs the truncation, and for a worktree the branch usually repeats the workspace name shown in full on the first row.
- **Workspace ID before `--source` in `report-metadata`:** On herdr 0.9.5, `--help` documents `report-metadata [OPTIONS] --source <ID> <WORKSPACE_ID>`, but that order fails with `unknown option: <source>` (exit 2); only `report-metadata <WORKSPACE_ID> --source <ID> ...` parses. Keep the positional first even if the help text suggests otherwise; the `report-metadata w1 --source` assertion in [test_contents.py](tests/contents/scripts/test_contents.py) pins it.
- **SSH-safe link opening:** When `$SSH_CONNECTION` is unset on macOS, `Enter` invokes `open`; over SSH, `Enter` copies via OSC 52 and shows a notification while the `fzf` preview prints full URLs for client-side `Ctrl+click`.
- **Workspace index built once per render:** Cross-workspace matching used to run `git` subprocesses for every (entry, live workspace) pair, so `Tab` into `all` mode took about 23 s with 58 entries and 41 workspaces. Building one index per render, and reading each workspace's branch from its `HEAD` file instead of spawning `git`, brought that to about 0.06 s. `git branch --show-current` stays as the fallback for layouts the file reader does not understand, such as reftable repositories, whose `HEAD` names the placeholder branch `.invalid`.
- **One process per mode toggle:** `Tab` and `ctrl-h` re-render the list and header in the same `picker-toggle` call and have fzf `cat` the results, because each extra `herdr-contents` start repeats Python startup and `herdr workspace list`.
- **Sidebar state glyphs:** In `all` mode, rows use the same colored glyph as the herdr 0.9.5 sidebar's "color dots" indicator (`state_icon` in `[ui.sidebar.spaces]`), so a state reads the same in both places. The preview keeps the state name next to the glyph, because the glyph alone does not tell `working` from `done`.
- **`{q}` in the add-link binding:** fzf skips an `execute` action when nothing matches unless its template contains `{q}`. Passing the query keeps `ctrl-a` usable on an empty or filtered-out list (it falls back to the current workspace), and a query that looks like a URL pre-fills the URL prompt.
- **Pre-filled edit prompts:** On a TTY, edit prompts insert the current value through readline so it can be changed in place or cleared. Without a TTY, they show it as a bracketed default that an empty answer keeps, which means a field cannot be cleared there.
- **Edits keep `norm_url` unique:** Editing a link to a URL whose `norm_url` is already in the entry merges the two links rather than leaving duplicates, since reverse lookup and deduplication assume one link per `norm_url`.
