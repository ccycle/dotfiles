---
name: cli-shortcut-snapshot
description: VHS-based CLI shortcut test and recording, and herdr-drive.py to send keys to a throwaway herdr and read its workspace/tab/pane state. --check mode runs structural assertions against the TUI's text snapshot (replaces the former pytest Tier B). Default mode records .webm for human review.
---

# CLI Shortcut Snapshot

Tests and records a CLI's configured shortcut actually firing, using VHS
tape files. Three modes:

- **`--check`** (automated): runs the tape, extracts the last text frame,
  and asserts structural markers from a `.assertions` file (e.g. "reviewr
  panel opened", "header rendered"). Replaces the former pytest-based
  Tier B.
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
# Automated test (structural assertions)
.agents/skills/cli-shortcut-snapshot/scripts/run.sh --check [path/to/*.tape]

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
4. Run `--check` to verify.

## What --check Does

1. Injects an `Output <tmp>.txt` directive into a temporary copy of the
   tape (the original tape stays unchanged).
2. Runs VHS inside the `cli-shortcut-snapshot` Nix devShell.
3. Extracts the last complete text frame from the `.txt` output (VHS
   concatenates all rendered frames separated by `─` lines).
4. Greps each pattern from the `.assertions` file against that frame.
5. Reports PASS (all patterns found) or FAIL (with the missing patterns
   and the full last frame for debugging).

## Known Constraints

- Not run in CI (no herdr session or VHS there). Locally,
  [verify-change](../verify-change/SKILL.md) runs every herdr tape in
  `--check` mode when the change touches the herdr config, herdr-contents, or this suite.
- For herdr, the tape must launch `herdr --session $SESSION_NAME` as its
  own foreground process. Remote control (`herdr pane send-keys`/
  `terminal attach`) does not reach herdr's keybinding router.
- [scripts/run.sh](scripts/run.sh) strips `HERDR_*` env vars before invoking VHS to
  bypass herdr's nested-herdr guard — safe because the recording always
  uses a disposable, isolated named session.
