# CLI Shortcut Snapshot Design

## Why This Exists

Tier A (`verify-change`'s `expected-bins.txt` check) confirms a CLI binary
is present after building, but says nothing about whether its _configuration_
actually works.
For interactive CLIs like herdr, the question is: does
pressing the configured shortcut key actually fire the bound action?

This suite answers that question using VHS tape files, in two modes:

- **`--check`** (automated, replaces the former pytest-based Tier B):
  runs the tape, captures the last rendered text frame, and asserts
  structural markers from a `.assertions` sidecar file.
- **default** (visual): records a `.webm` video for human review.

## Why the Remote Approach Does Not Work

Driving an already-running herdr session remotely (`herdr pane send-keys`,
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
That passes the guard, and it keeps the caller's socket and binary paths out of the recording.

### Leftover Servers

A tape may move `XDG_CONFIG_HOME` to a private directory, where `herdr session stop` run by
[scripts/run.sh](scripts/run.sh) cannot see the session.
Cleanup therefore also finds `herdr server` processes by the `SESSION_NAME` they inherit from the runner,
so no tape has to report where it put its config.

A killed runner runs no `EXIT` trap, so a watcher in its own process group repeats that cleanup once the runner is gone.
It does not cover a kill that walks the process tree and takes the watcher too,
nor a server that starts after the runner alone was killed and the tape kept running.

### Leftover Chrome

VHS renders through a headless Chrome that go-rod starts in its own process group with leakless off,
so a `vhs` killed by SIGKILL, by the `timeout` kill-after, or by Ctrl+C leaves that Chrome running under PID 1.
Until 2026-12-26, cancelled runs of the `tui-snapshots.yaml` workflow (see Not in CI) left such Chrome sets running as root on the Forgejo runner.
go-rod puts Chrome's `--user-data-dir` under `TMPDIR`, which `nix develop` sets to a fresh `nix-shell.*` directory per run.
The runner records that directory, so cleanup and the watcher kill exactly the Chrome this run started: never a concurrent run's, never the user's browser.
Pointing `TMPDIR` at the runner's own work directory instead was rejected:
the longer path pushed herdr's socket in `herdr-attachments-focus-sync` past the 104-byte macOS socket path limit.

## Why VHS

VHS was initially rejected because it drives whatever shell/command it
spawns through the same raw-pty-byte-injection mechanism that doesn't work
for herdr's _remote_ control path.
Once the target shifted from "drive an existing session remotely" to
"launch the CLI as its own foreground process," that objection no longer
applies — VHS's actual purpose (record a real interactive terminal session
driven by literal typed input) is exactly this suite's use case.

Dependencies (`vhs`, `ttyd`, `ffmpeg`) are all plain prebuilt nixpkgs
packages; `pkgs.vhs` pulls in `ttyd`/`ffmpeg` automatically.
The `cli-shortcut-snapshot` devShell in `flake.nix` only needs to list `vhs`.

## Waiting in Tapes

VHS types on its own clock, and keys sent before the program that should read them is up get lost or truncated.
A tape therefore gates each step on screen state (`Wait+Screen`), not on a `Sleep` long enough for a typical machine:
a cold `cargo build` in a fresh worktree is enough to break a fixed delay.
The marker must not appear in the typed command itself, or the wait passes immediately.

herdr is the one case with no usable marker: on 0.9.5 the pane prompt is drawn before the client handles the prefix key,
and a `Ctrl+B` sent in that window goes to the pane (lost at 300 ms after the prompt, handled at 600 ms).
A short settle `Sleep` follows the prompt wait for this reason, and waiting for the `PREFIX` banner makes a lost prefix fail at that step.

## Structural Assertions and Goldens (--check mode)

`--check` uses two checks on the last rendered text frame.

- Structural assertions, a `.assertions` sidecar file with one extended-regex pattern per line, say why the tape exists (did the panel open? is the header present?) and name the marker that went missing.
- A `.golden` sidecar holds the whole frame. Any other visible change fails too, so a UI change cannot pass unnoticed: it has to rewrite the golden (`--update-golden`), which puts the change in the diff.

Goldens were first rejected because the reviewr panel showed the checkout's own git diff, which changes on every commit.
They became workable by removing host and run state from the frame rather than filtering it out afterwards:

- Tapes whose frame would show host state run against fixtures: reviewr opens on a throwaway repository, and the omni tape runs herdr under a temporary `HOME` holding only the omni plugin's registry entry ([scripts/isolated-home.sh](scripts/isolated-home.sh)). That `HOME` sits in `/tmp` because macOS limits a Unix socket path to 104 bytes and herdr's session socket lives below it.
- What only varies by run is normalized before comparing: the branch name (herdr shows it, and the checkout directory named after it, as the workspace label), temporary paths, commit hashes, ahead/behind counts, durations, plugin versions, the bash prompt (`$` for a user, `#` for the root CI runner), spinner glyphs, and runs of spaces, so a longer branch name does not shift the padding.
- `run.sh` exports `PROMPT_COMMAND="set +m"`, which herdr's pane shells inherit: with job control on, bash sometimes printed `child setpgid ...: Operation not permitted` above a command's output and shifted the frame by a row (seen once in CI).
- The checkout must be named after its branch, as in the herdr worktree layout and in CI; `run.sh` refuses `--check` otherwise instead of comparing a label it cannot normalize.

The `.txt` output is generated by injecting an `Output <file>.txt`
directive into a temporary copy of the tape.
VHS's `.txt` output concatenates all rendered frames separated by `─`
lines; [scripts/extract-last-frame.sh](scripts/extract-last-frame.sh) extracts just the last one.

## Time Limit per Tape

A hung `vhs` must fail its tape instead of stalling the whole suite.
The limit sits inside `nix develop`, so it does not count the shell build and always has the dev shell's `timeout`.
It is several times the slowest tape (`herdr-attachments-focus-sync`, 78 s).
`--foreground` keeps `vhs` in the script's process group so Ctrl+C still reaches it;
a hung tape stopped this way left no `ttyd`, browser, or herdr process behind.

## Why pytest Was Removed

The former Tier B (`tests/cli-config-behavior/test_herdr_shortcuts.py`)
used Python's `pty`/`subprocess` to launch `herdr --session <name>`,
drain the PTY in a background thread, send `ctrl+b`/`ctrl+r` as raw
bytes, and assert on `herdr --session <name> pane list` JSON (pane count
increase).
This worked but required a Python devShell with pytest/pytest-html, a
dedicated skill, its own run.sh, and ~110 lines of non-trivial PTY
management code.
VHS's `.tape` DSL does exactly the same thing (launch herdr, type keys,
wait) in 12 lines, and the structural assertion replaces the JSON-API
pane-count check with a text-frame pattern match that also catches visual
regressions pytest could not (panel border missing, header text changed).
The Python test's PTY drain thread is no longer needed because VHS manages
its own terminal lifecycle.

## Publishing (.webm mode)

Same pattern as [modules/navidrome/tests/e2e/scripts/run.sh](../../modules/navidrome/tests/e2e/scripts/run.sh): copies `.webm` +
`player.html` into `modules/static-reports`'s
`dataDir/<branch-slug>/cli-shortcut-snapshot/<tape-name>/`, prunes entries
older than 14 days, `trap cleanup EXIT`.

## Gallery

The gallery is a standing catalog of the operations this repo expects
(shortcuts, script invocations) that a person can browse without reading
the scripts.
It is separate from the branch recordings above on purpose: those are
overwritten per branch and pruned after 14 days, while the gallery must
stay put.
The prune in [scripts/run.sh](scripts/run.sh) only matches directories exactly three levels below
`dataDir`, so the gallery keeps to `gallery/<tape>.mp4` and stays out of reach.

Demos show the expected use, not the test output: a stream of `ok` / `FAIL`
lines proves a script works but does not tell a reader how to call it.
Tests stay in their `*.test.sh` files.

- [scripts/gallery.sh](scripts/gallery.sh) runs every tape through `run.sh --check --video`, so a demo
  that no longer matches the real behavior fails instead of being published.
- It replaces `gallery/` only after all tapes pass, so a failing tape never
  leaves the gallery half-updated or empty.
- Title, description, and the `transcript` choice live in a `<tape>.about`
  sidecar, required for every tape. VHS tapes have no metadata field, and comments would be unenforced
  claims.
- The page shows branch, commit, and time so a stale gallery is visible.
- The gallery is meant to be read on a phone too, so it uses MP4 (H.264) instead
  of WebM: iOS Safari plays WebM only from 17.4, and at this content the MP4 is
  about the same size. The branch recordings stay `.webm`.
- The recordings are 1200 px or more wide, so on a phone the terminal text in
  the video is too small to read inline. Each card can therefore carry the
  tape's last text frame in a collapsed block; `transcript: yes|no` in the
  `.about` file chooses per tape, because a TUI frame of box-drawing characters
  reads worse as text than as video. Fullscreen and pinch zoom cover the video
  itself. Narrow re-recordings and script-driven playback were left out: they
  double the tapes and iOS pauses off-screen videos anyway.
- Publishing is manual, like the rest of this suite. A scheduler was left
  out until staleness shows up as a real problem.
- No poster images: `ffmpeg` is only on `PATH` inside VHS's wrapper.
- Demos that need secrets build a disposable repo with a dummy age key through
  [make-fixture-repo.sh](../../.agents/skills/credentials-manager/scripts/make-fixture-repo.sh), the same fixture the script tests use, inside a
  `Hide` / `Show` block so the video starts at the first real command.
- The herdr-attachments demo opens its fixture repository with `herdr worktree create`, not `herdr workspace create`:
  on herdr 0.9.5 only worktree-backed workspaces report `worktree.checkout_path`, which herdr-attachments needs to find the workspace to report tokens to.
  Its fake `gh` makes the PR state deterministic without network access.

## Not in CI

The tapes ran in a `tui-snapshots.yaml` workflow until 2026-12-26, when it was removed to make CI faster.
It was the slowest workflow (run p90 594s) and the flakiest (10 of 50 runs failed, 8 of them passed on a rerun of the same commit), so it set the time from push to a green PR.
The runner-specific setup it needed (`VHS_NO_SANDBOX`, `LANG`, `__NIX_DARWIN_SET_ENVIRONMENT_DONE`, plugins in the runner's `HOME`) is in that workflow's git history.

Locally, [verify-change](../../.agents/skills/verify-change/scripts/check.sh)
runs every herdr tape in `--check` mode whenever the change touches
anything under [modules/herdr](../../modules/herdr/) or this suite.
Before that gate existed the tapes were manual-only, and a config change that
stopped drawing the sidebar broke `herdr-reviewr-toggle.assertions` without
anyone noticing until the tape was next run by hand six days later.
