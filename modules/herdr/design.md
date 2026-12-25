# herdr Design

## Purpose

Install herdr itself, its repo-managed configuration, and any missing plugins declaratively during activation, while plugin upgrades stay manual via `herdr-install-plugins`.

## Non-Goals

- Updating or pinning third-party herdr plugins during activation.
- Packaging third-party herdr plugins as Nix derivations. First-party plugins authored in this repository (such as [herdr-attachments](attachments/design.md)) are built with Nix and deployed by home-manager into `~/.config/herdr/*-plugin/`.

## Why This Structure

`home.activation.herdr-plugins-install` runs [install-plugins.sh](install-plugins.sh) with `--missing-only`, which checks `herdr plugin list --json` by plugin ID and installs or links only plugins that are not yet registered, skipping existing ones without contacting GitHub.
Upgrades remain manual by running `herdr-install-plugins` without `--missing-only`.
If a first-time install fails during activation, it logs a warning instead of aborting the deploy.

The script also includes `worktreeinclude` (used by [.worktreeinclude](../../.worktreeinclude)) and removes stale local registrations whose manifest no longer exists (such as the retired `ccycle.links`).
`devswha.ovis` is excluded because it is not referenced anywhere in this repository and overlaps with Tailscale SSH.

Plugin configuration files stay declarative.
They are plain symlinks into the repository and cannot fail a build.
They are also harmless when the plugin is not installed yet.

The pi and antigravity-cli agent-state integrations stay in activation.
`herdr integration install` only writes local files from the herdr binary already in the closure, so it has no network or upstream-build failure mode.

## antigravity-cli Integration Guard

`agy` panes resume after a herdr restart only if `hooks.json` in the antigravity-cli config directory runs herdr's hook script on `PreInvocation`, because that hook is what reports the conversation ID.
`herdr integration status` cannot tell whether it does: it reads only the version marker inside the hook script, so it prints `current` even when `hooks.json` points at a path that no longer exists, as after the home-directory rename.
`agy` hooks fail open, so a dead path breaks session restore silently.
[install-antigravity-integration.sh](install-antigravity-integration.sh) therefore skips the install only when the status is current and `hooks.json` also names the live hook script.
Reinstalling is safe because herdr rewrites only the `herdr` group of `hooks.json`.
The integration lives in this module rather than in [antigravity-cli](../antigravity-cli/design.md) because it is herdr's integration, installed by the herdr binary like the pi one.

## Rejected Alternatives

- **Package plugins with Nix outside the system closure** (a separate flake output built on demand): upstream ships plugins as herdr-managed checkouts with their own build scripts, not as source Nix can build reproducibly.
  Wrapping them would add fixed-output hashes to maintain for every upstream release, and that is exactly the kind of breakage this design avoids.
- **Keep activation but guard it with a timeout**: that limits the delay, but the deploy still depends on GitHub and upstream scripts, and a failure is still easy to miss.

## Built-in Actions Before Custom Keys

Before adding or extending a `[[keys.command]]` in [config.toml](config.toml), check herdr's built-in `keys.*` actions for one that already covers it, and use the built-in if it does.
The reference for the installed version (`herdr --version`) is `docs/next/website/src/data/config-reference.json` in herdrdev/herdr.
A custom prefix+o fzf picker was built and debugged before anyone noticed it duplicated the built-in Go to navigator (`keys.goto`), and was removed in PR #181.
A custom key stays only when no built-in does the job, as with prefix+i.

## Command Palette

Every `[[keys.command]]` entry in [config.toml](config.toml) carries a `description` so `prefix+?` shows its purpose instead of `custom command`.
herdr 0.9.5's `prefix+?` help overlay only views and filters static text, and `herdr-omni` does not read `[[keys.command]]`, so `prefix+space` launches [command-palette.py](command-palette.py) inside a popup to pick and run custom commands and built-in actions via `fzf`.

- [command-palette.py](command-palette.py) reads `config.toml` directly via `tomllib` so adding or editing a custom command updates the palette without maintaining a second command list.
- `shell` entries start detached in a new session, `plugin_action` entries invoke `herdr plugin action invoke`, and `popup` or `pane` entries `exec` in place because herdr allows only one open popup at a time.
- The list mirrors the `prefix+?` overlay (its category headings in its order, bold key, plain description, no type column or preview) so both screens read alike; when the popup is too narrow for one line per command, as on an iPhone SSH client, each description moves under its key, as the overlay does.
- herdr has no method that triggers a built-in `keys.*` action by name, so the palette reproduces those the socket API can express.
  Actions that exist only in the client UI (help, settings, detach, the workspace picker, Go to, resize mode, the sidebar toggle) stay out rather than appear as rows that do nothing; `prefix+?` lists them.
  One-step moves that are unbound by default (pane resize, tab reorder) also stay out: repeating them through a popup is slower than binding a key.
- Key labels of built-in actions come from `herdr --default-config` overlaid with `config.toml`, so a rebind or a herdr upgrade does not leave stale labels.
- Closing or removing asks for confirmation even where the native key does not, because one row off in a filtered list is an easier mistake than a wrong chord.

## Pane Focus History

prefix+ctrl+left and prefix+ctrl+right step back and forward through pane focus like a browser.
ctrl+shift+arrow stays bound as a one-chord alias, but Terminal.app has no default mapping for it, so herdr never receives it there; the prefixed chord reaches herdr from any terminal that sends the standard ctrl+arrow sequence.
herdr 0.9.5 has no such action: `last_pane` only toggles between two panes, and `previous_*` / `next_*` follow list order, not focus order.
The socket API offers `events.subscribe` (`pane_focused`) and `pane.focus`, so the [focus-history](focus-history/home.nix) child module runs a launchd agent that records the stack and the two key commands walk it.

- The stack is reset whenever the agent (re)connects, because pane IDs from a previous server run may name different panes.
- `back` / `forward` record the pane they focus as an expected event while holding the state lock, and the watcher consumes one expected entry per matching `pane_focused` event instead of pushing it.
  The events arrive after the command returns, so comparing against the current stack position cannot recognize them: a second move may already have advanced it.
  Expectations expire after a few seconds because herdr emits no event when the target is already focused.
- Focusing a new pane after going back drops the forward entries, as a browser does.
- Closed panes are skipped when stepping.
- Every `back` / `forward` appends one line to the watcher's log, because a keybinding-launched command has no visible stderr and an absent `pane.focus` call cannot tell "key never arrived" from "no live pane".
- Re-check each herdr release for a native action; if one appears, delete the module and bind the native action instead.

## Hidden Sidebar by Default

With dozens of worktree workspaces open, the always-visible sidebar puts every workspace and agent in view at once, which is too much information to take in.
herdr starts with the sidebar hidden, and a workspace with one tab hides its tab row.
The full list is one keypress away (prefix+b toggles the sidebar), and navigation goes through the built-in Go to navigator and the attention-only prefix+i picker instead of scanning the sidebar.

## Links to Workspaces

The calm top screen works only if moving between agents is cheap.
The [herdr-attachments plugin](attachments/plugin/herdr-plugin.toml) makes a Ctrl+click on a link in any pane focus the workspace it names.
It never creates, closes, or starts anything.

Links name a workspace by its label, not its ID.
Labels survive a server restart and a worktree reopen; IDs change when a worktree is reopened.
Labels are not unique, so a missing or ambiguous label does nothing and logs the reason in the plugin log.
It never guesses.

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

The plugin is linked by the hand-run install script, like every other plugin.
The handler validates the URL itself and passes only the validated label or name to herdr, because the URL is whatever text a pane printed.

### Rejected: an OS-level `herdr://` URL scheme

An OS-level handler would also make links in Obsidian and the browser work, but it runs on the machine where the click happens.
herdr is used from a MacBook over Tailscale SSH to the server, so a handler registered on the server never sees those clicks.
A handler on the MacBook would need SSH back to the server on every click, and Tailscale SSH `check` mode asks for periodic re-authentication.
Registering the handler also needs an AppleScript applet and an explicit `lsregister`, because LaunchServices does not pick up apps that home-manager links.

## Trade-offs

Plugin versions are no longer declared or pinned in the repository.
A fresh machine has no plugins until the install script runs, and each host can drift to whatever upstream version it last updated to.
This is accepted because plugins were never pinned before either: activation installed the latest upstream version.
The exception is `herdr.auto-title`, installed at its `stable` ref: the default branch builds from source and needs a Go toolchain, while `stable` is the latest release with a prebuilt binary, and `herdr plugin update` stays on the installed ref.

`ui.prompt_new_tab_name` is off because the auto-title plugin treats a name typed at that prompt as manual and never renames the tab.

The config and scripts are out-of-store symlinks into the main checkout (`custom.dotfiles.dir`), not into the worktree being edited.
Edits take effect without a rebuild, but herdr always runs what main has: a worktree that lags main may hold a different `config.toml` than the live one.
When debugging live herdr behavior, diff `~/.config/herdr/config.toml` against the worktree copy first, and rebase the worktree onto main before editing.
A merged change reaches herdr only after the main checkout is fast-forwarded and `herdr server reload-config` runs.

## Top Workspace

The top screen is one workspace labelled `top` whose tabs each run a chat agent in a single pane, so with the sidebar hidden one agent is the whole screen.
It only takes requests: every change goes to its own herdr worktree, so top is always free for the next one.
herdr restores workspaces across restarts, so nothing keeps it alive; prefix+shift+t ([open-top.sh](open-top.sh)) focuses it, recreates it when it was closed, and opens a new tab with another agent when top already has one.
prefix+t ([prompt-top.sh](prompt-top.sh)) captures a request in a popup and submits it to a new agent in its own unfocused top tab, so requests do not pile into one conversation and an idea costs no context switch.
Ideas arrive while another is being written and herdr allows one popup at a time, so the popup itself holds several drafts.
It uses fzf as the line editor rather than `read -e`, because only fzf can save the line on every keystroke and so keep it when the popup is closed or killed.
It does not wait for the reply or for delivery: the popup closes on submit, because waiting for an agent to start would hold up the work it was meant not to interrupt.
Delivery therefore outlives the popup, and herdr kills a popup's plain background jobs, so it ignores SIGHUP.
Nobody is watching it, so a failure raises a toast and keeps the text on disk; deliveries take turns because concurrent ones would claim the same agent name.
A killed delivery can do neither, so the popup also reports a kept text that no delivery process names; the lock cannot tell, because a queued delivery does not hold it.
Toasts need `ui.toast.delivery` set: with herdr's default, `notification show` reports success and draws nothing.

The directory, the agent kind and the kind-specific flags differ per machine and per consuming flake, so they live in an env file in the consumer's own repository, linked out of store so edits need no rebuild.
The agent kind is therefore not checked at build time.

"Never implement here" is enforced by a PreToolUse hook ([top-workspace-guard.py](../claude/hooks/top-workspace-guard.py)) that resolves the label of the session's own workspace, not by flags on the agent's command line.
herdr restores a pane's agent with `claude --resume <id>`, and anyone can start `claude` in the pane by hand, so no start path carries the flags reliably; the workspace label is the only signal every path shares.
The prompt file in top.env only tells the agent why it is refused.

Coverage per agent kind:

- Claude Code runs the guards directly.
- Antigravity CLI, pi and opencode run the same guard scripts through one payload adapter (see [antigravity-cli](../antigravity-cli/design.md#herdr-guards-run-through-an-adapter-not-a-port)), each from its own tool-call hook: a `hooks.json` entry for Antigravity CLI, an extension for pi (see [pi](../pi/design.md#herdr-guards-extension)) and a plugin for opencode (see [opencode](../opencode/design.md#herdr-guards-plugin)).

Trade-offs of the hook:

- Bash stays allowed because dispatching needs it, so write detection is lexical: redirections, file-mutating commands and work-tree-changing git subcommands outside temporary directories are refused, while code run through an interpreter (`python -c`) or command substitution is not inspected.
- It fails closed: when the workspace lookup fails, a file-changing call is refused rather than allowed.

Rejected: `--disallowedTools` in top.env (lost on restore, and a second copy of the rule); a `permissions.deny` entry (settings apply to every session and cannot depend on the workspace).

Non-goals: landing in `top` on every attach (herdr restores the last focus, and forcing it needs a plugin startup hook), and any poller that refreshes a summary.

## Workspace Pins and Order

herdr 0.9.5 has no pin and no workspace-move key, but its socket API takes `workspace.move_block`, and the sidebar draws the list in that order.
[order-workspaces.sh](order-workspaces.sh) uses it for grouping, pinning and moving up/down.

- herdr's list order is the only stored order. New workspaces and worktrees are appended at the end, so they land below the pinned ones on their own, and the script needs no hook on creation.
- Pins are a list of workspace IDs in `herdr.pins` next to the session socket. IDs and list order survive a server restart, while metadata tokens do not, so the 📌 token is only a display cache, refreshed on every run. Closed workspaces are dropped from the file on the next run.
- The sidebar draws every workspace of one repo as one block, at the position of the block's earliest member, wherever the others sit in the list. Inside a block the primary workspaces come first and the linked worktrees nest under the last primary in list order; neither the older ID nor the `worktree open` source decides it. So the script reorders the sidebar's own units, whole repo blocks and the worktrees within a block, and a worktree cannot leave its repo block.
- Pinning a worktree pins its whole block, because the worktree cannot leave the block and pinning it should still bring it to the top. Inside the block it goes above its unpinned siblings.
- Moves do not cross the pinned/unpinned boundary, so the pinned area only changes through pin and unpin.
- The sidebar has fixed sections (spaces and agents), so pinned workspaces cannot get a section of their own without an upstream change. Instead, a `$pin_divider` token on the last pinned workspace draws a line in a third sidebar row; the row takes no space on workspaces without the token.
- The script calls herdr through `HERDR_BIN_PATH`, which herdr sets for keybinding commands, because the keybinding shell's PATH depends on the environment the server started in.

## Isolated Testing

Keybindings, popups and link handlers are tested against a throwaway server driven by [herdr-drive.py](../../.agents/skills/cli-shortcut-snapshot/scripts/herdr-drive.py), never the live session.

- Never stop a test server with `HERDR_SESSION=<name>` from inside a live pane: the inherited `HERDR_SOCKET_PATH` wins and stops the user's `default` session.
- When a binding seems dead, also send a plain control key such as `\x07` to tell a harness failure from a binding failure.
- Simulate Ctrl+click with the socket method `pane.link.activate {pane_id, viewport_row, col}`, because pty-injected mouse bytes do not reach the client.
