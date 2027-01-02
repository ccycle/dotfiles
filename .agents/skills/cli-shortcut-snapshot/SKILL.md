---
name: cli-shortcut-snapshot
description: CLI shortcut snapshot tests driven through a throwaway herdr, and herdr-drive.py to send keys to a throwaway herdr and read its workspace/tab/pane state. --check compares the last screen as text with structural assertions and a golden file. Use to test or capture what a CLI/TUI shortcut does.
---

# CLI Shortcut Snapshot

Tests that a CLI's configured shortcut actually fires, with tapes: bash scripts that drive a
throwaway herdr. Two modes:

- **`--check`** (default): runs the tape, asserts structural markers from a `.assertions` file
  (e.g. "reviewr panel opened", "header rendered") against the last screen, and compares the
  normalized screen with the tape's `.golden` file.
- **`--update-golden`**: same run, but writes the `.golden` file. Use it when a change alters a
  tape's screen on purpose; the PR diff then shows the new screen.

See [tests/cli-shortcut-snapshot/design.md](../../../tests/cli-shortcut-snapshot/design.md) for the full rationale,
including why the target CLI must be launched as its own foreground process.

## Usage

```bash
# Automated test (structural assertions and golden)
.agents/skills/cli-shortcut-snapshot/scripts/run.sh --check [path/to/*.tape]

# Accept a changed frame as the new golden
.agents/skills/cli-shortcut-snapshot/scripts/run.sh --update-golden [path/to/*.tape]
```

Defaults to `tests/cli-shortcut-snapshot/tapes/herdr-reviewr-toggle.tape`.

## Checking herdr State After Keys

A tape only sees the screen. To check what a keybinding or popup did to the session, run
[herdr-drive.py](scripts/herdr-drive.py): it starts a throwaway herdr with the given config,
sends each input, prints the focused workspace/tab/pane and the tab and pane lists, then removes everything it made.

```bash
.agents/skills/cli-shortcut-snapshot/scripts/herdr-drive.py --screen modules/herdr/config.toml . \
  '\x02' ' ' 'split pane vertically' '\r'
```

The config's directory is linked as `~/.config/herdr/scripts`, so bindings run the checkout's scripts.

## Trying a Popup Script by Hand

A popup binding such as `prefix+space` runs the deployed command.
To try a worktree's unmerged command, build and run it in a real herdr pane from the worktree root,
here for the command palette:

```bash
cargo build --release --manifest-path modules/herdr/command-palette/Cargo.toml
HERDR_CONFIG_PATH=$PWD/modules/herdr/config.toml HERDR_ACTIVE_WORKSPACE_ID=$HERDR_WORKSPACE_ID HERDR_ACTIVE_TAB_ID=$HERDR_TAB_ID HERDR_ACTIVE_PANE_ID=$HERDR_PANE_ID modules/herdr/command-palette/target/release/herdr-command-palette
```

- Selected entries really execute, against that tab and workspace.
- Entries that call `$HOME/.config/herdr/scripts/` or an installed command still run the deployed copy.
- The pane's size differs from the popup's, so check layout accordingly.

A PR report for a herdr TUI change includes this command, adapted to the changed script.

## Trying the Whole Config in a Nested Session

To try a worktree's unmerged keybindings and the scripts they call, start a throwaway herdr:

```bash
.agents/skills/cli-shortcut-snapshot/scripts/try-config.sh start
.agents/skills/cli-shortcut-snapshot/scripts/try-config.sh stop
```

`start` prints an attach command that works from inside a herdr tab; the inner prefix is `ctrl+a`.

- The config is a copy taken at `start`; restart after editing it. Edits to scripts apply immediately.
- Plugins, installed commands and their state are the deployed ones, shared with the live session.

## Adding a New Test

1. Write a `.tape` file in `tests/cli-shortcut-snapshot/tapes/`: bash, starting with
   `start <cols> <rows>`, using `run_line`, `type_text`, `keys`, `wait_screen <regex> [seconds]`,
   `settle`, `start_herdr` and `prefix` from
   [drive.sh](../../../tests/cli-shortcut-snapshot/scripts/drive.sh).
2. Write a `.assertions` file next to it (same basename) with one
   extended-regex pattern per line — every pattern must appear in the
   last screen for the test to pass.
3. Run `--update-golden` to create the `.golden` file, read it, then run `--check` to verify.
   A screen that shows host state (your workspaces, sessions, the checkout's diff) needs a fixture first, as the reviewr and omni tapes do.

## Known Constraints

- CI does not run the tapes. Locally,
  [verify-change](../verify-change/SKILL.md) runs the tapes in `--check` mode:
  the `secret-*` tapes when the change touches the credentials-manager scripts,
  the others when it touches modules/herdr, and all of them when it touches this suite.
- `--check` needs the checkout directory named after its branch (herdr worktree layout).
- For herdr, the tape must launch `herdr --session $SESSION_NAME` as its
  own foreground process (`start_herdr`). Keys sent to the herdr that owns a pane
  (`pane send-keys`/`terminal attach`) do not reach its keybinding router.
- [scripts/run.sh](scripts/run.sh) drops the caller's `HERDR_*` env vars to
  bypass herdr's nested-herdr guard — safe because the test always
  uses a disposable, isolated named session.
