# herdr Design

## Purpose

Install herdr itself, its repo-managed configuration, and any missing plugins declaratively during activation, while plugin upgrades stay manual via `herdr-install-plugins`.

herdr-context is pinned to a tag together with the Rust toolchain its build uses.
The build would otherwise use the host's `stable` toolchain, which rustup only advances when asked, and can be older than the crate's `rust-version`.
Upgrading means bumping both in [install-plugins.sh](install-plugins.sh).

## Non-Goals

- Packaging third-party herdr plugins as Nix derivations.

## Why This Structure

Plugin configuration files stay declarative.
They are plain symlinks into the repository and cannot fail a build.
They are also harmless when the plugin is not installed yet.

The pi and antigravity-cli agent-state integrations stay in activation.
`herdr integration install` only writes local files from the herdr binary already in the closure, so it has no network or upstream-build failure mode.

## herdr-dagr Skill and Binary

The `dagr-producer` skill and the `dagr` command it validates with resolve through `~/.local/share/herdr-dagr`, which the install script points at the plugin checkout herdr installed.
The skill, the validator and the pane are then one revision, with no second pin to bump.
Until the plugin is installed the links dangle.
The release tag on the plugin entry avoids a Cargo build; changing it takes effect only after `herdr plugin uninstall herdr-dagr`, because installed plugins are never reinstalled.

## antigravity-cli Integration Guard

`agy` panes resume after a herdr restart only if `hooks.json` in the antigravity-cli config directory runs herdr's hook script on `PreInvocation`, because that hook is what reports the conversation ID.
`herdr integration status` cannot tell whether it does: it reads only the version marker inside the hook script, so it prints `current` even when `hooks.json` points at a path that no longer exists, as after the home-directory rename.
`agy` hooks fail open, so a dead path breaks session restore silently.
Reinstalling is safe because herdr rewrites only the `herdr` group of `hooks.json`.
The integration lives in this module rather than in [antigravity-cli](../antigravity-cli/design.md) because it is herdr's integration, installed by the herdr binary like the pi one.

## Rejected Alternatives

- **Package plugins with Nix outside the system closure** (a separate flake output built on demand): upstream ships plugins as herdr-managed checkouts with their own build scripts, not as source Nix can build reproducibly.
  Wrapping them would add fixed-output hashes to maintain for every upstream release, and that is exactly the kind of breakage this design avoids.
- **Keep activation but guard it with a timeout**: that limits the delay, but the deploy still depends on GitHub and upstream scripts, and a failure is still easy to miss.

## Command Palette

herdr 0.9.5's `prefix+?` help overlay only views and filters static text, and `herdr-omni` does not read `[[keys.command]]`, so `prefix+space` launches [herdr-command-palette](command-palette/src/main.rs) inside a popup to pick and run custom commands and built-in actions via `fzf`.

- The palette reads `config.toml` directly so adding or editing a custom command updates the palette without maintaining a second command list.
- herdr has no method that triggers a built-in `keys.*` action by name, so the palette reproduces those the socket API can express.
  Actions that exist only in the client UI (help, settings, detach, the workspace picker, Go to, resize mode, the sidebar toggle) stay out rather than appear as rows that do nothing; `prefix+?` lists them.
  One-step moves that are unbound by default (pane resize, tab reorder) also stay out: repeating them through a popup is slower than binding a key.

## Pane Focus History

prefix+ctrl+left and prefix+ctrl+right step back and forward through pane focus like a browser.
ctrl+shift+arrow stays bound as a one-chord alias, but Terminal.app has no default mapping for it, so herdr never receives it there; the prefixed chord reaches herdr from any terminal that sends the standard ctrl+arrow sequence.
herdr 0.9.5 has no such action: `last_pane` only toggles between two panes, and `previous_*` / `next_*` follow list order, not focus order.
The socket API offers `events.subscribe` (`pane_focused`) and `pane.focus`, so the [focus-history](focus-history/home.nix) child module runs a launchd agent that records the stack and the two key commands walk it.
The watcher and the key commands are one Rust binary, so a key press pays no interpreter start ([why](../claude/design.md#hooks-as-rust-binaries)); the palette is a separate crate because it is a separate feature.

The watcher recognizes the focus events that `back` / `forward` cause as expected events, not by comparing against the current stack position: the events arrive after the command returns, so a second move may already have advanced the position.

## Hidden Sidebar by Default

With dozens of worktree workspaces open, the always-visible sidebar puts every workspace and agent in view at once, which is too much information to take in.
The full list is one keypress away (prefix+b toggles the sidebar), and navigation goes through the built-in Go to navigator and the attention-only prefix+i picker instead of scanning the sidebar.

## Links to Workspaces

The calm top screen works only if moving between agents is cheap.
The [herdr-attachments plugin](attachments/plugin/herdr-plugin.toml) makes a Ctrl+click on a link in any pane focus the workspace it names.

Links name a workspace by its label, not its ID.
Labels survive a server restart and a worktree reopen; IDs change when a worktree is reopened.

There are two link forms because herdr detects a custom scheme only inside an OSC 8 hyperlink.
`herdr://workspace/<label>` is the canonical form for anything that can emit OSC 8.
`http://herdr.invalid/workspace/<label>` is the fallback for plain-text output such as agent replies, which herdr detects as an ordinary URL.
herdr opens unmatched http(s) links in the browser of the machine running the client, so the fallback has to be harmless there.
`.invalid` is reserved never to resolve ([RFC 2606](https://www.rfc-editor.org/rfc/rfc2606.txt)), so a click without the plugin fails at DNS and the label goes nowhere.
No established convention exists for this; Zotero, for example, has no official http form of its `zotero://` links.
The two usual workarounds are worse here.
A real redirect domain sends every clicked label to a third party.
A localhost HTTP endpoint needs a resident server, and any web page can send it requests ([Zotero's connector server docs](https://www.zotero.org/support/dev/client_coding/connector_http_server)).

The click has to reach herdr as Ctrl+left-click, and the terminal on the clicking machine decides that.
Ghostty forwards it while herdr captures the mouse ([ghostty commit 57d7145](https://github.com/ghostty-org/ghostty/commit/57d71450ab0437018aee3da8b6e14bffcc95c89b)).
iTerm2 turns Ctrl+click into a right-click unless Settings → Pointer → "Ctrl-click reported to apps, does not open menu" is on ([iTerm2 docs](https://iterm2.com/3.5/documentation-preferences-pointer.html)).
iTerm2 is not managed by this repository, so that setting is a manual step on each Mac that uses it.

### Rejected: an OS-level `herdr://` URL scheme

An OS-level handler would also make links in Obsidian and the browser work, but it runs on the machine where the click happens.
herdr is used from a MacBook over Tailscale SSH to the server, so a handler registered on the server never sees those clicks.
A handler on the MacBook would need SSH back to the server on every click, and Tailscale SSH `check` mode asks for periodic re-authentication.
Registering the handler also needs an AppleScript applet and an explicit `lsregister`, because LaunchServices does not pick up apps that home-manager links.

## Trade-offs

Plugin versions are no longer declared or pinned in the repository.
A fresh machine has no plugins until the install script runs, and each host can drift to whatever upstream version it last updated to.
Entries with an explicit ref are the exception.
This is accepted because plugins were never pinned before either: activation installed the latest upstream version.

The config and scripts are out-of-store symlinks into the main checkout (`custom.dotfiles.dir`), not into the worktree being edited.
Edits take effect without a rebuild, but herdr always runs what main has: a worktree that lags main may hold a different `config.toml` than the live one.
A merged change reaches herdr only after the main checkout is fast-forwarded and `herdr server reload-config` runs.

## Top Workspace

The top screen is one workspace labelled `top` whose tabs each run a chat agent in a single pane, so with the sidebar hidden one agent is the whole screen.
It only takes requests, so it is always free for the next one.
herdr restores workspaces across restarts, so nothing keeps it alive; [open-top.sh](open-top.sh) recreates it on demand.
prefix+t ([prompt-top.sh](prompt-top.sh)) captures a request in a popup and submits it to a new agent in its own unfocused top tab, so requests do not pile into one conversation and an idea costs no context switch.
The popup takes a single line with `read -e`.
Holding several drafts in an fzf-based popup was tried and dropped as too heavy for how rarely more than one prompt is sent.
The popup finds a killed delivery's kept text by checking that no delivery process names it, not by asking the delivery lock, because a queued delivery does not hold the lock.
A delivery that finds the new agent not ready keeps its log even when the prompt is then sent, because the screen herdr saw as blocked cannot be recovered afterwards.

The directory, the agent kind and the kind-specific flags differ per machine and per consuming flake, so they live in an env file in the consumer's own repository, linked out of store so edits need no rebuild.
The agent kind is therefore not checked at build time.

"Never implement here" is enforced by a PreToolUse hook ([top-workspace-guard](../claude/hooks/src/bin/top-workspace-guard.rs)) that resolves the label of the session's own workspace, not by flags on the agent's command line.
herdr restores a pane's agent with `claude --resume <id>`, and anyone can start `claude` in the pane by hand, so no start path carries the flags reliably; the workspace label is the only signal every path shares.
The prompt file in top.env is not an enforcement path: it tells the agent why it is refused and how to take a request.

Trade-offs of the hook:

- Bash stays allowed because dispatching needs it, so write detection is lexical: redirections, file-mutating commands and work-tree-changing git subcommands outside temporary directories and the Claude memory directories are refused, while code run through an interpreter (`python -c`) or command substitution is not inspected.

Rejected: `--disallowedTools` in top.env (lost on restore, and a second copy of the rule); a `permissions.deny` entry (settings apply to every session and cannot depend on the workspace).

A request is often too thin to show its problem, and a misread one surfaces only after its worktree exists, so the top agent reads the code before it dispatches.
Its question is scoped to readings that change the solution, because a question costs the context switch the top workspace exists to avoid.

Rejected: asking about every request (spends that switch even when the answer changes nothing); leaving the question to the worktree agent (it surfaces in a tab that is easy to miss, after the worktree already exists).

The top agent follows each dispatch to its end and reports in the tab that took the request, so the user learns a request is finished, or waiting on them, without visiting its worktree.
The wait runs as a background task of the top agent's own session, which re-invokes it when the dispatched agent stops and leaves the tab free for new requests meanwhile; it ends with the dispatch and needs no service, launchd job, or monitor agent.
The tab is therefore not closed when the worktree goes away: removal is the moment the report is written.

Rejected: a launchd poller or monitor agent reporting every dispatch (a second process to keep alive for what the requesting session can do itself); closing the tab after a toast (`herdr notification show`) instead (transient, and can race the close).

Non-goals: landing in `top` on every attach (herdr restores the last focus, and forcing it needs a plugin startup hook), and any poller that refreshes a summary.

## Workspace Pins and Order

herdr 0.9.5 has no pin and no workspace-move key, but its socket API takes `workspace.move_block`, and the sidebar draws the list in that order.
[order-workspaces.sh](order-workspaces.sh) uses it for grouping, pinning and moving up/down.

- herdr's list order is the only stored order. New workspaces and worktrees are appended at the end, so they land below the pinned ones on their own, and the script needs no hook on creation.
- Pins are stored as workspace IDs because IDs and list order survive a server restart while metadata tokens do not, so the 📌 token is only a display cache, refreshed on every run.
- The sidebar draws every workspace of one repo as one block, at the position of the block's earliest member, wherever the others sit in the list. Inside a block the primary workspaces come first and the linked worktrees nest under the last primary in list order; neither the older ID nor the `worktree open` source decides it. So the script reorders the sidebar's own units, whole repo blocks and the worktrees within a block, and a worktree cannot leave its repo block.
- The sidebar has fixed sections (spaces and agents), so pinned workspaces cannot get a section of their own without an upstream change. Instead, a `$pin_divider` token on the last pinned workspace draws a line in a third sidebar row; the row takes no space on workspaces without the token.

## Isolated Testing

Keybindings, popups and link handlers are tested against a throwaway server driven by [herdr-drive.py](../../.agents/skills/cli-shortcut-snapshot/scripts/herdr-drive.py), never the live session.

- When a binding seems dead, also send a plain control key such as `\x07` to tell a harness failure from a binding failure.
- Simulate Ctrl+click with the socket method `pane.link.activate {pane_id, viewport_row, col}`, because pty-injected mouse bytes do not reach the client.

## Unenforced Constraints

- Before adding or extending a `[[keys.command]]` in [config.toml](config.toml), check herdr's built-in `keys.*` actions (`docs/next/website/src/data/config-reference.json` in herdrdev/herdr, at the installed `herdr --version`) and use the built-in if one covers it.
  A custom prefix+o fzf picker duplicated the built-in Go to navigator (`keys.goto`) and was removed in PR #181; a custom key stays only when no built-in does the job, as with prefix+i.
  Not enforced: whether a custom command does what a built-in does is a judgment about behavior, and a key or name comparison cannot see it.
- Re-check each herdr release for a native pane-focus history action; if one appears, delete [focus-history](focus-history/home.nix) and bind the native action.
  Not enforced: the action's name is unknown in advance, and a version tripwire would fail every automated herdr bump.
- When debugging live herdr behavior, diff `~/.config/herdr/config.toml` against the worktree copy first, and rebase the worktree onto main before editing.
  Not enforced: it is a step in an agent's debugging session, not a property of the repository a check can read.
- Never stop a test server with `HERDR_SESSION=<name>` from inside a live pane: the inherited `HERDR_SOCKET_PATH` wins and stops the user's `default` session.
  [herdr-drive.py](../../.agents/skills/cli-shortcut-snapshot/scripts/herdr-drive.py) starts and stops its server with a clean environment, so the harness cannot do it; a hand-typed command is a runtime action no repository check sees.
