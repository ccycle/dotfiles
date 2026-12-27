---
name: herdr-tab-handoff
description: Pre-type a command into a new Herdr tab for the user to review and press Enter. Use when a command is permission-denied, needs sudo/interactive auth, fails with locked rbw, or is long-running to watch. Requires HERDR_ENV=1.
---

# Herdr Tab Handoff

Prepare a command in a separate Herdr tab, typed but not executed, so the user
can review it and press Enter themselves.
This is the Herdr-native form of the "human-only action" case in
[ask-me-to-do](../ask-me-to-do/SKILL.md).
A handoff involves no question to the user.

## When to use

- Permission-denied or safety-blocked command (even if the user already approved it in conversation).
- Command needing a sudo password — only after running the exact command with `sudo -n` failed with "a password is required" (passwordless sudo commands run directly).
- Password, interactive TTY, or interactive auth (e.g. `rbw unlock`, `gcloud auth login`).
- Locked `rbw` errors ("rbw is locked", "the vault is locked", "run 'rbw unlock'", "is rbw unlocked?"): hand off `rbw unlock` instead of asking in chat. Agent push, commit signing, `fj`, `gh` and `bws-agent` do not use rbw, so their failures are not fixed by unlocking.
- Long-running command the user wants to watch.

## The one rule that must not bend

**Never press Enter for the user.**
Do not use `herdr pane run`, `herdr pane send-keys ... enter`, a trailing
newline in `send-text`, or any other way of submitting the typed line.

When the reason you could not run the command is a permission denial or a
safety check, executing it through another pane would circumvent that check.
The user reading the exact command and pressing Enter is the entire point of
this skill, not a formality.
The same flow applies to the other cases (sudo, interactive prompts, long
runs): you type, the user executes.

## Prerequisite

```bash
test "${HERDR_ENV:-}" = 1
```

If this fails, you are not inside Herdr.
Fall back to the `!`-prefix suggestion from
[ask-me-to-do](../ask-me-to-do/SKILL.md) and do not use this skill.

## Steps

1. **Create an unfocused tab** with a short purpose label, in the caller's
   workspace and directory.
   Read the IDs from the JSON; never predict them.

   ```bash
   out=$(herdr tab create --workspace "$HERDR_WORKSPACE_ID" --cwd "$PWD" --label <short-purpose> --no-focus)
   tab=$(printf '%s' "$out" | jq -r .result.tab.tab_id)
   pane=$(printf '%s' "$out" | jq -r .result.root_pane.pane_id)
   ```

2. **Wait for the shell prompt** so the text does not race shell startup.

   ```bash
   herdr pane wait-output "$pane" --regex '\S' --timeout 10000
   ```

3. **Type the exact command without Enter.**
   Pass it as one argument.
   If it contains single quotes, quote it so the typed line is byte-for-byte
   what you intend.
   Never type secret values; let the command fetch them, or let the user type
   them at the prompt.

   ```bash
   herdr pane send-text "$pane" '<exact command>'
   ```

   For a sudo command while the user is away from the Mac (they said so, or
   `$SSH_TTY`/`$SSH_CONNECTION` is set), type `ssh -t localhost sudo <cmd>`
   instead, and tell them to expect two password prompts (SSH login, then
   sudo).
   A Herdr pane runs under the herdr server in the GUI session and carries no
   SSH variables, so when sudo's PAM stack has `pam_tid.so`, plain `sudo`
   there waits for a Touch ID dialog on the Mac's screen.

4. **Tell the user which tab to open**, with the tab label and the exact
   command, and that they must review it and press Enter.
   Do not ask them to report back: you watch the pane yourself.

5. **Watch the pane in the background** with
   [scripts/wait-handoff.sh](scripts/wait-handoff.sh) (deployed as
   `~/.claude/skills/herdr-tab-handoff/scripts/wait-handoff.sh`), passing the
   last line of the typed command as `--line`.
   It only reads the pane, so the time the user takes to start the command or
   type a password is just waiting, not a reason to ask.

   ```bash
   ~/.claude/skills/herdr-tab-handoff/scripts/wait-handoff.sh "$pane" --line '<exact command>' --timeout 86400
   ```

   Keep the timeout at a day: every expiry wakes you and re-sends your whole
   context, and a user may leave a command open overnight.

   Run it as the background command itself, with nothing chained after it
   (no `; echo exit=$?`): the task notification reports the last command's exit
   status, and you act on that status.

   Act on its exit status:
   - `0` (ran, shell back at its prompt): go to step 6.
   - `3` (still running at the timeout): tell the user in one line that it is
     still running, and start the same wait again. Never ask whether it has
     finished.
   - `2` (never started): read the pane. If the typed line is gone, type it
     again (step 3). Tell the user in one line that the command is still
     waiting in the tab, and start the same wait again.
   - `4` (the user closed the tab): treat it as declined and report that.

6. **Read the result** once the wait exits 0:

   ```bash
   herdr pane read "$pane" --source recent-unwrapped --lines 50
   ```

   Then verify the outcome independently with your own read-only commands
   (e.g. `rbw unlocked`, `ls`, `df`, `git status`): a command interrupted with
   Ctrl-C also returns the shell to its prompt.
   Interpret it yourself and report; never ask the user to summarize the
   output.
   After `rbw unlock`, continue the original task once `rbw unlocked` exits 0.

7. **Close only the tab you created**, once you have what you need.
   "What you need" includes what the user needs: when the command prints
   something the user must copy or read (signature, code, URL, report), keep
   the tab open until the effect of that use is verified or the user says they
   are done.
   Close it with
   [scripts/close-handoff.sh](scripts/close-handoff.sh), never with a bare
   `herdr tab close`: a shell back at its prompt can still have background
   jobs from the command, and closing the tab kills them.

   ```bash
   ~/.claude/skills/herdr-tab-handoff/scripts/close-handoff.sh "$pane" "$tab" --timeout 60
   ```

   On exit `3` the tab is still open and the output lists what is running.
   If it is work that will finish, run the same script again in the background
   with `--timeout 86400`.
   Otherwise (a server the command is meant to leave running) keep the tab and
   tell the user.

   If the user chose not to run it, still close the tab the same way.
   If the user wants to keep the tab, leave it open and say so.
