# herdr Design

## Purpose

Install herdr itself and its repo-managed configuration declaratively, while herdr plugins stay outside every `darwin-rebuild` and comin deploy.

## Non-Goals

- Installing, updating, or pinning herdr plugins during activation.
- Packaging herdr plugins as Nix derivations.

## Why This Structure

herdr plugins are installed by `herdr plugin install`, which clones a GitHub repository and runs the plugin's own build steps (shell scripts that download or compile binaries).
That is a network fetch plus arbitrary upstream code, and it used to run inside home-manager activation on every deploy.
Activation had no timeout, so a hung fetch or build stalled the whole deploy, and an install failure only printed a warning that nobody read in the comin log.
Plugins are therefore installed by a script the user runs by hand.
A broken plugin now shows up where the user is looking, and it cannot block configuration changes from reaching the hosts.

Plugin configuration files stay declarative.
They are plain symlinks into the repository and cannot fail a build.
They are also harmless when the plugin is not installed yet.

The pi agent-state integration stays in activation.
`herdr integration install` only writes a local file from the herdr binary already in the closure, so it has no network or upstream-build failure mode.

## Rejected Alternatives

- **Package plugins with Nix outside the system closure** (a separate flake output built on demand): upstream ships plugins as herdr-managed checkouts with their own build scripts, not as source Nix can build reproducibly.
  Wrapping them would add fixed-output hashes to maintain for every upstream release, and that is exactly the kind of breakage this design avoids.
- **Keep activation but guard it with a timeout**: that limits the delay, but the deploy still depends on GitHub and upstream scripts, and a failure is still easy to miss.

## Built-in Actions Before Custom Keys

Before adding or extending a `[[keys.command]]` in [config.toml](config.toml), check herdr's built-in `keys.*` actions for one that already covers it, and use the built-in if it does.
The reference for the installed version (`herdr --version`) is `docs/next/website/src/data/config-reference.json` in herdrdev/herdr.
A custom prefix+o fzf picker was built and debugged before anyone noticed it duplicated the built-in Go to navigator (`keys.goto`), and was removed in PR #181.
A custom key stays only when no built-in does the job, as with prefix+i.

## Hidden Sidebar by Default

With dozens of worktree workspaces open, the always-visible sidebar puts every workspace and agent in view at once, which is too much information to take in.
herdr starts with the sidebar hidden, and a workspace with one tab hides its tab row.
The full list is one keypress away (prefix+b toggles the sidebar), and navigation goes through the built-in Go to navigator and the attention-only prefix+i picker instead of scanning the sidebar.

## Trade-offs

Plugin versions are no longer declared or pinned in the repository.
A fresh machine has no plugins until the install script runs, and each host can drift to whatever upstream version it last updated to.
This is accepted because plugins were never pinned before either: activation installed the latest upstream version.

The config and scripts are out-of-store symlinks into the main checkout (`custom.dotfiles.dir`), not into the worktree being edited.
Edits take effect without a rebuild, but herdr always runs what main has: a worktree that lags main may hold a different `config.toml` than the live one.
When debugging live herdr behavior, diff `~/.config/herdr/config.toml` against the worktree copy first, and rebase the worktree onto main before editing.
A merged change reaches herdr only after the main checkout is fast-forwarded and `herdr server reload-config` runs.

## Top Workspace

The top screen is one workspace labelled `top`: a single tab with a single pane running a chat agent.
With the sidebar and the single-tab bar hidden, that pane is the whole screen, and the agent drives the others through the existing `herdr` and `herdr-next` skills.
herdr restores workspaces, panes and focus across restarts, so nothing keeps the workspace alive.
prefix+t runs [open-top.sh](open-top.sh), which focuses it by label, creates it when it was closed, and starts the chat agent when the workspace has none.

The directory and the agent kind differ per machine, but [config.toml](config.toml) is one static file shared by every host and by dotfiles-work.
They are therefore the Nix options `custom.herdr.top.dir` and `custom.herdr.top.agentKind`, which have no default so a consumer that forgets them fails to build.
[home.nix](home.nix) renders them into `~/.config/herdr/top.env`, the only generated file, and the script stays a real file with a test.
The personal profile in [flake.nix](../../flake.nix) sets both with `mkDefault`: the dotfiles checkout and `claude`.
A flake that does not use that profile sets its own values.

Non-goals: landing in `top` on every attach (herdr restores the last focus, and forcing it needs a plugin startup hook), and any poller that refreshes a summary.
