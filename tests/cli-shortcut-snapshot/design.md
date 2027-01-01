# CLI Shortcut Snapshot Design

## Why This Exists

Tier A (`verify-change`'s `expected-bins.txt` check) confirms a CLI binary
is present after building, but says nothing about whether its _configuration_
actually works.
For interactive CLIs like herdr, the question is: does
pressing the configured shortcut key actually fire the bound action?

This suite answers that question with tapes: bash scripts that drive herdr through the helpers in
[scripts/drive.sh](scripts/drive.sh).
Each run compares the last screen, as text, with committed files.

## Why the Remote Approach Does Not Work

Sending keys to the herdr that owns a pane (`herdr pane send-keys`,
`herdr terminal attach <existing-terminal-id>`) never reaches herdr's
keybinding router — it injects raw bytes straight into the pane's PTY, or
(for `terminal attach`) renders correctly but still doesn't route keys,
because the connection isn't recognized as a genuine interactive client.
Verified empirically with herdr's own built-in `prefix+z` (zoom) binding
on a freshly created scratch pane.

## Why This Works

`herdr --session <name>` launches herdr itself as the foreground process
reading raw stdin — the same code path a human sitting at a real terminal
exercises, not herdr's separate remote-control socket API.
Verified empirically:

- `ctrl+b` rendered herdr's own `PREFIX` indicator banner (proof the
  keybinding router engaged).
- `ctrl+b` then `z` set `zoomed: true` in `herdr pane layout`'s output.
- [modules/herdr/config.toml](../../modules/herdr/config.toml)'s actual `prefix+ctrl+r` ->
  `persiyanov.reviewr.toggle` binding opened the reviewr panel.

A tape therefore runs the herdr under test inside a pane of a second, throwaway headless herdr.
`pane send-keys` to that pane writes into its pty, which the inner herdr reads as its own stdin,
and `pane read --source visible` returns what the inner herdr drew.
The outer server has its own config directory and never touches the live session,
and `headless_cols`/`headless_rows` give each tape its terminal size
(a pane is one column narrower than `headless_cols`, so the runner adds it back).

[scripts/run.sh](scripts/run.sh) sets `HERDR_CONFIG_PATH` to the checkout's own
[modules/herdr/config.toml](../../modules/herdr/config.toml). The live `~/.config/herdr/config.toml` is a
symlink into the main checkout, so without it a tape run from a worktree
would test main's bindings and a broken binding would surface only after merge.

The config calls deployed scripts (`$HOME/.config/herdr/scripts/<name>`), which
[modules/herdr/home.nix](../../modules/herdr/home.nix) symlinks to the main checkout.
[rewrite-config.sh](../../.agents/skills/cli-shortcut-snapshot/scripts/rewrite-config.sh)
therefore writes a copy of the config with each such path rewritten to
the checkout's own `modules/herdr/<name>`, so a tape exercises the branch's scripts too.

### The Nested-herdr Guard

Running `herdr --session <name>` from inside another herdr-managed pane
fails with `nested herdr is disabled by default`.
[scripts/run.sh](scripts/run.sh) drops every `HERDR_*` variable it inherits before setting its own.
That passes the guard, and it keeps the caller's socket and binary paths out of the test.

### Leftover Servers

A tape may move `XDG_CONFIG_HOME` to a private directory, where `herdr session stop` run by
[scripts/run.sh](scripts/run.sh) cannot see the session.
Cleanup therefore also finds `herdr server` processes by the `SESSION_NAME` they inherit from the runner,
so no tape has to report where it put its config.

A killed runner runs no `EXIT` trap, so a watcher in its own process group repeats that cleanup once the runner is gone.
The outer server inherits `SESSION_NAME` too, so the same search finds it.
The watcher does not cover a kill that walks the process tree and takes the watcher too,
nor a server that starts after the runner alone was killed and the tape kept running.

## Why No Video Recorder

VHS was dropped because starting its headless browser cost about 15 s per tape before any step ran; do not bring back a video recorder for checks.

## Waiting in Tapes

Keys sent before the program that should read them is up get lost or truncated.
A tape therefore gates each step on screen state (`wait_screen`), not on a `sleep` long enough for a typical machine:
a cold `cargo build` in a fresh worktree is enough to break a fixed delay.
The marker must not appear in the typed command itself, or the wait passes immediately.

`wait_screen` matches the whole screen itself because `herdr pane wait-output` matches one line at a time (seen on 0.9.5), so a gate spanning lines could never pass.

herdr is the one case with no usable marker: on 0.9.5 the pane prompt is drawn before the client handles the prefix key,
and a `ctrl+b` sent in that window goes to the pane (lost at 300 ms after the prompt, handled at 600 ms).
A short settle `sleep` follows the prompt wait for this reason, and waiting for the `PREFIX` banner makes a lost prefix fail at that step.

## Structural Assertions and Goldens

A run uses two checks on the last screen.

- Structural assertions, a `.assertions` sidecar file with one extended-regex pattern per line, say why the tape exists (did the panel open? is the header present?) and name the marker that went missing.
- A `.golden` sidecar holds the whole frame. Any other visible change fails too, so a UI change cannot pass unnoticed: it has to rewrite the golden (`--update-golden`), which puts the change in the diff.

Goldens were first rejected because the reviewr panel showed the checkout's own git diff, which changes on every commit.
They became workable by removing host and run state from the frame rather than filtering it out afterwards:

- Tapes whose frame would show host state run against fixtures: reviewr opens on a throwaway repository, and the omni tape runs herdr under a temporary `HOME` holding only the omni plugin's registry entry ([scripts/isolated-home.sh](scripts/isolated-home.sh)). That `HOME` sits in `/tmp` because macOS limits a Unix socket path to 104 bytes and herdr's session socket lives below it.
- What only varies by run is normalized before comparing: the branch name (herdr shows it, and the checkout directory named after it, as the workspace label), temporary paths, commit hashes, ahead/behind counts, durations, plugin versions, herdr's `●` badge on `menu` (it appears for host state such as an agent integration that `herdr integration status` reports as needing repair), the bash prompt (`$` for a user, `#` for the root CI runner), spinner glyphs, and runs of spaces, so a longer branch name does not shift the padding.
- `run.sh` exports `PROMPT_COMMAND="set +m"`, which herdr's pane shells inherit: with job control on, bash sometimes printed `child setpgid ...: Operation not permitted` above a command's output and shifted the frame by a row (seen once in CI).
- The checkout must be named after its branch, as in the herdr worktree layout and in CI; `run.sh` refuses `--check` otherwise instead of comparing a label it cannot normalize.

## Time Limit per Tape

A hung tape must fail instead of stalling the whole suite.
The limit sits inside `nix develop`, so it does not count the shell build and always has the dev shell's `timeout`.
`--foreground` keeps the tape in the script's process group so Ctrl+C still reaches it.

## Why pytest Was Removed

The former Tier B (`tests/cli-config-behavior/test_herdr_shortcuts.py`)
used Python's `pty`/`subprocess` to launch `herdr --session <name>`,
drain the PTY in a background thread, send `ctrl+b`/`ctrl+r` as raw
bytes, and assert on `herdr --session <name> pane list` JSON (pane count
increase).
This worked but required a Python devShell with pytest/pytest-html, a
dedicated skill, its own run.sh, and ~110 lines of non-trivial PTY
management code.
The tapes do the same in a few lines each, and a text frame also catches visual regressions
pytest could not (panel border missing, header text changed).

## No Gallery

A browsable page of recordings was removed with the video recorder: the committed `.golden` files already are the last screens.

## Fixture Repositories

- Tapes that need secrets build a disposable repo with a dummy age key through
  [make-fixture-repo.sh](../../.agents/skills/credentials-manager/scripts/make-fixture-repo.sh), the same fixture the script tests use.
- The herdr-attachments tapes open their fixture repository with `herdr worktree create`, not `herdr workspace create`:
  on herdr 0.9.5 only worktree-backed workspaces report `worktree.checkout_path`, which herdr-attachments needs to find the workspace to report tokens to.
  Its fake `gh` makes the PR state deterministic without network access.

## Not in CI

The tapes ran in a `tui-snapshots.yaml` workflow until 2026-12-26, when it was removed to make CI faster.
It was the slowest workflow (run p90 594s) and the flakiest (10 of 50 runs failed, 8 of them passed on a rerun of the same commit), so it set the time from push to a green PR.
The runner-specific setup it needed (a browser sandbox override, `LANG`, `__NIX_DARWIN_SET_ENVIRONMENT_DONE`, plugins in the runner's `HOME`) is in that workflow's git history.

Locally, [verify-change](../../.agents/skills/verify-change/scripts/check.sh)
runs the tapes in `--check` mode, gated by what they drive:
the `secret-*` tapes on the [credentials-manager scripts](../../.agents/skills/credentials-manager/scripts),
every other tape on [modules/herdr](../../modules/herdr/), and all of them on this suite.
A new tape falls in the herdr group unless it is named `secret-*`, so no tape name is left unrun.
Before that gate existed the tapes were manual-only, and a config change that
stopped drawing the sidebar broke `herdr-reviewr-toggle.assertions` without
anyone noticing until the tape was next run by hand six days later.
