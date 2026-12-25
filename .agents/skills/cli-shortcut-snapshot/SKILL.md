---
name: cli-shortcut-snapshot
description: VHS-based CLI shortcut test and recording, and herdr-drive.py to send keys to a throwaway herdr and read its workspace/tab/pane state. --check mode runs structural assertions against the TUI's text snapshot (replaces the former pytest Tier B). Default mode records .webm for human review.
---

# CLI Shortcut Snapshot

Tests and records a CLI's configured shortcut actually firing, using VHS
tape files. Three modes:

- **`--check`** (automated): runs the tape, extracts the last text frame,
  asserts structural markers from a `.assertions` file (e.g. "reviewr
  panel opened", "header rendered"), and compares the normalized frame with
  the tape's `.golden` file. Replaces the former pytest-based Tier B.
- **`--update-golden`**: same run, but writes the `.golden` file. Use it when
  a change alters a tape's frame on purpose; the PR then needs a human (see
  [the review gate](../triage-prs/design.md)), and its body shows the golden diff and the recording.
- **default** (visual): records a `.webm` video and publishes it for human
  review, printing the URL and the local `demo.webm` path (the URL sits behind auth,
  so read the file for frame extraction).
- **`gallery.sh`** (standing catalog): checks every tape, then publishes all
  recordings as one browsable page of demos of the operations this repo
  expects.

See [tests/cli-shortcut-snapshot/design.md](../../../tests/cli-shortcut-snapshot/design.md) for the full rationale,
including why the target CLI must be launched as its own foreground process.

## Usage

```bash
# Automated test (structural assertions and golden)
.agents/skills/cli-shortcut-snapshot/scripts/run.sh --check [path/to/*.tape]

# Accept a changed frame as the new golden
.agents/skills/cli-shortcut-snapshot/scripts/run.sh --update-golden [path/to/*.tape]

# Visual recording for human review
.agents/skills/cli-shortcut-snapshot/scripts/run.sh [path/to/*.tape]

# Publish every tape as the gallery (checks first; replaces gallery/ only if all pass)
tests/cli-shortcut-snapshot/scripts/gallery.sh
```

The gallery logic (failure leaves the published gallery untouched, escaping, stale files) is covered by
[gallery.test.sh](../../../tests/cli-shortcut-snapshot/scripts/gallery.test.sh), which stubs VHS and publishes to a temp directory (`GALLERY_DIR`).

Defaults to `tests/cli-shortcut-snapshot/tapes/herdr-reviewr-toggle.tape`.

## Checking herdr State After Keys

VHS only sees the screen. To check what a keybinding or popup did to the session, run
[herdr-drive.py](scripts/herdr-drive.py): it starts a throwaway herdr with the given config,
sends each input, prints the focused workspace/tab/pane and the tab and pane lists, then removes everything it made.

```bash
.agents/skills/cli-shortcut-snapshot/scripts/herdr-drive.py --screen modules/herdr/config.toml . \
  '\x02' ' ' 'split pane vertically' '\r'
```

The config's directory is linked as `~/.config/herdr/scripts`, so bindings run the checkout's scripts.

## Trying a Popup Script by Hand

A popup binding such as `prefix+space` runs the deployed script, which is the main checkout's.
To try a worktree's unmerged script, run it in a real herdr pane from the worktree root,
here for the command palette:

```bash
HERDR_CONFIG_PATH=$PWD/modules/herdr/config.toml HERDR_ACTIVE_WORKSPACE_ID=$HERDR_WORKSPACE_ID HERDR_ACTIVE_TAB_ID=$HERDR_TAB_ID HERDR_ACTIVE_PANE_ID=$HERDR_PANE_ID modules/herdr/command-palette.py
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

1. Write a `.tape` file in `tests/cli-shortcut-snapshot/tapes/` that
   launches the target CLI and sends the key sequence.
2. Write a `.assertions` file next to it (same basename) with one
   extended-regex pattern per line — every pattern must appear in the
   last rendered text frame for the test to pass.
3. Write a `.about` file next to it with a `title:` line, a `description:`
   line, and a `transcript: yes` or `transcript: no` line (whether the card
   shows the last text frame as collapsed text; use `no` for box-drawing TUIs).
   `gallery.sh` refuses a tape without them.
4. Run `--update-golden` to create the `.golden` file, read it, then run `--check` to verify.
   A frame that shows host state (your workspaces, sessions, the checkout's diff) needs a fixture first, as the reviewr and omni tapes do.

## What --check Does

1. Injects an `Output <tmp>.txt` directive into a temporary copy of the
   tape (the original tape stays unchanged).
2. Runs VHS inside the `cli-shortcut-snapshot` Nix devShell.
3. Extracts the last complete text frame from the `.txt` output (VHS
   concatenates all rendered frames separated by `─` lines).
4. Greps each pattern from the `.assertions` file against that frame.
5. Normalizes the frame and diffs it against the `.golden` file.
6. Reports PASS, or FAIL with the missing patterns and the full last frame,
   or with the golden diff.

## Known Constraints

- CI runs every tape in `--check` mode
  ([tui-snapshots.yaml](../../../.forgejo/workflows/tui-snapshots.yaml)). Locally,
  [verify-change](../verify-change/SKILL.md) runs every herdr tape in
  `--check` mode when the change touches the herdr config, herdr-attachments, or this suite.
- `--check` needs the checkout directory named after its branch (herdr worktree layout).
- For herdr, the tape must launch `herdr --session $SESSION_NAME` as its
  own foreground process. Remote control (`herdr pane send-keys`/
  `terminal attach`) does not reach herdr's keybinding router.
- [scripts/run.sh](scripts/run.sh) strips `HERDR_*` env vars before invoking VHS to
  bypass herdr's nested-herdr guard — safe because the recording always
  uses a disposable, isolated named session.
