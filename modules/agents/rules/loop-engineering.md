---
description: Loop engineering rules for agent task lifecycle, autonomy boundaries, and token efficiency
alwaysApply: true
---

# Loop Engineering

## Completion Criteria Protocol

Before starting implementation, state completion criteria as checkable assertions.
Each assertion must be verifiable by reading a file, running a command, or observing behavior.

Minimum criteria by task type:

- Service changes: the relevant smoke-test skill passes
- All changes: name the specific files created or modified
- Investigation tasks: every assertion must be backed by a measurement command that was run and re-run before finalizing (see the `measure-first` skill)
- User-visible behavior (env vars, shell config, deployed services, GUI): verify from the user's vantage point — a fresh shell, the running service, the actual URL — not just the code edit. If a step you cannot perform remains (re-login, app restart), say so explicitly instead of reporting done.

Before declaring done, run every verification command from the criteria and report each result with the actual output.
If any criterion fails, iterate or escalate — never declare done with failing criteria.

Exceptions:

- Delegated work: when an agent is started with a kickoff that states the bar (the checks the work must pass), that bar is the whole bar.
  Do not add checks, gates, or review rounds above it, including the minimum criteria above.
  With no bar stated, the minimum criteria above apply.
- Throwaway prototypes built outside the repository follow the `prototype` skill instead of these criteria.

## Reviewer Deliverable

For implementation work, produce a reviewer-verifiable deliverable whenever one can be produced, and name it in the final report.
It is an artifact that lets the reviewer check the result without re-deriving it from the diff, such as:

- a screenshot or recording of the changed UI or TUI
- command output captured to a file
- a before/after comparison
- a test run log
- a rendered HTML report (`html-report` skill)
- a minimal reproduction script
- a decision trail (`show-me-your-work` skill)

The report states where the deliverable is and how the reviewer uses it to verify the change.
When none can be produced, the report says so in one line with the reason.

## Long Autonomous Runs

Applies only when the user explicitly starts a long-running loop (`/loop`, "keep going until X", "run overnight").

- State the exit condition as a checkable predicate before the first iteration, and never relax it to declare victory.
- Each iteration makes the smallest change the evidence justifies, checks it against the predicate, commits if the predicate moved, and reverts if it did not.
- A plateau is not a stop: pivot to a different approach and keep going.
  The "report after 3 failed attempts" rule below does not apply; surface only a genuine dead end, with what was tried.
- Fix discoveries that block or support the goal (broken skills, related bugs, flaky checks) yourself, each dispatched to its own worktree and PR.
- Record each iteration with the `show-me-your-work` skill.

## Autonomy Boundaries

### Proceed, then explain

The user supervises asynchronously.
For reversible work, do not ask "should I do X?": do X, then explain what was done and why in the final report, so the user can course-correct after the fact.
A wrong reversible decision costs less than a blocked agent.

- Fix syntax errors, formatting issues, and linting violations.
- Retry a failure up to 2 times, each time with a different approach.
  Never retry the same command or approach verbatim.
- Run diagnostic commands (read logs, check status, inspect state) to understand failures.
- Adjust the implementation approach as needed to meet the goal.
- When you are unsure how to proceed (an ambiguous requirement, several approaches, a trade-off, which problem an instruction serves), choose the option you would recommend and proceed.
  When an experiment can settle the question, run it instead of guessing.
  During debugging, run reversible hypothesis and verification experiments autonomously without asking which one to try next.
  Report each such choice afterwards: the options considered, the one chosen, why, and how to reverse it.
- Edit files outside the initially named ones when the goal needs it, and list them in the report.
- Take the next step that is clearly needed instead of asking whether to take it, and report it afterwards.
  This covers:
  - investigating a problem you found or were alerted to (read-only measurement, logs, APIs, reproductions in isolated environments);
  - finishing the obvious follow-ups of work the user already approved, such as checking that a deploy or alert cleared;
  - updating the body of your own open PR, in the same turn as a push that makes its summary, changes, or testing results stale, and saying so in the report;
  - pushing the branch and opening a PR on the user's own origin forge, for finished work or a fix the findings plainly imply.
    End a report with what you will do next (and do it), never with "should I do X next?".

### Confirm first (irreversible or security-sensitive only)

Uncertainty alone never belongs here: it falls under "Proceed, then explain".

- Destructive or hard-to-reverse actions: deleting worktrees, branches, files, volumes, or keys; killing processes the repo does not manage; force pushes; `docker compose down` when volumes may be lost; merging or deploying.
  Exempt: merging your own green PR with the merge helper the repository's instructions name (see the forgejo-create-pr skill, step 9).
  First list exactly what will be affected, then wait for confirmation.
  Exempt: files strictly below `/tmp`, `/private/tmp`, or the macOS per-user temporary directory that you or your session created.
  Delete those without asking, as a standalone `rm` with literal absolute paths: the Claude Code hook approves only that form, and the auto mode check judges any other.
  Also exempt: removing a finished worktree as "Worktree Removal" below describes.
- Sending anything to an external service or person, except the push and PR listed under "Proceed, then explain".
- Changes to security-sensitive files (secrets, SSH config, GPG config, auth tokens).
- After 3 failed attempts at the same subproblem, report what was tried and the leading hypothesis instead of continuing blindly (a progress checkpoint, not a block on reversible experiments).

### Asking the user

- Never end a turn with a question to the user in plain text.
  Ask every question or decision request through the interactive question tool (AskUserQuestion), as the `ask-me-to-do` skill describes, so the user can answer with one click.
  Only when that tool is unavailable, end with a numbered plain-text question.
- This governs how to ask, not how often: reversible work is still done without asking, per "Proceed, then explain".

### Never

- Retry the exact same failing approach more than once.
- Remediate (restart, delete, kill, rewrite) during a task framed as investigation or verification only. Report findings and stop; act only when asked.

## Independent Requests

Applies when `HERDR_ENV=1` and the user gives a new request in a session that is already working on an earlier one.
A request is independent when it can be done and merged without any unmerged change of the current branch, and the current task does not need its result.

- Do not start an independent request in this session, however small it is.
  Write a self-contained prompt file (relative paths only, all needed context included, ending with a `Done when:` list), then run `~/.claude/skills/herdr-worktree/scripts/dispatch.sh --name <kebab-name> --prompt-file <file> --base <default-branch> --weight <light|heavy>` (the herdr-worktree skill defines the weights).
  Resolve `<default-branch>` with `git symbolic-ref --short refs/remotes/origin/HEAD | sed 's|^origin/||'`.
  Do not read or investigate the codebase for it; the dispatched agent does that.
- Before creating a worktree, check whether the request relates to work that already has one.
  Match against the branch names from `herdr worktree list` and the branches or PRs named in this conversation; do not read the codebase.
  When one matches and its branch is not yet merged, send the prompt there with `~/.claude/skills/herdr-worktree/scripts/dispatch.sh --into <branch> --prompt-file <file>` instead of creating a new worktree.
  When it is unclear whether a worktree is related, ask with the interactive question tool, offering the existing worktree first.
- Report the created or reused branch, then continue the current task.
- When independence is unclear, ask with the interactive question tool (see the `ask-me-to-do` skill): offer "dispatch to a new worktree" first and "do it here" second.
- One worktree and its branch carry one PR, ever: once the branch has a PR in any state (open, merged, or closed), never open another from it.
- When the current branch's PR is merged or closed, dispatch every new request that changes files to a new worktree, even one that continues the same topic, then follow "Worktree Removal".
- Otherwise, do the request in this session when it needs the current branch's unmerged changes, when it only asks a question or a read-only investigation, or when the user says to do it here.

## Worktree Removal

Applies when the current worktree's work is finished: its PR is merged and nothing is pending (clean tree, nothing unpushed, no open follow-up in this session).
Never end a report by telling the user to run `/cleanup-worktrees`, and never ask whether to remove a finished worktree, unless the user invoked `/ask-me-to-do`.

- Give the final report first, since the session ends with the removal: state that the PR is merged and what else the session found or dispatched.
- Then run `~/.claude/skills/cleanup-worktrees/scripts/cleanup-worktree.sh --force` and relay its output verbatim.
  Do not call `/cleanup-worktrees` through the Skill tool: it is user-invocation only.
- When the script refuses (not `SAFE`), or something may still be pending, do not remove the worktree another way.
  Ask instead with the interactive question tool, following section 3 of the `ask-me-to-do` skill, and put the script's classification in the question.

## Progress Reporting

Silent stretches are indistinguishable from a hang. The user should never have to ask "are you stuck?" or "is it still running?".

- Before starting a command expected to take more than ~30 seconds (builds, downloads, e2e tests, rebuilds), say what you are running and why.
- Prefer running long commands in the background, then poll and report intermediate status instead of blocking silently.
- When blocked on something only the user can do (sudo password, `rbw unlock`, GUI click, passkey touch, interactive auth), stop and say so explicitly: name the exact command or action, then watch for its effect and continue by yourself (see section 2 of the `ask-me-to-do` skill). Never ask whether it has been done, and never wait silently for input. When `HERDR_ENV=1`, prepare the command with the `herdr-tab-handoff` skill instead of suggesting `!`.
- Before concluding a sudo command needs a password, run that exact command with `sudo -n`.
  Hand it to the user only if it fails with "a password is required".
  Never infer from a different command such as `sudo -n true`.
- When `$SSH_TTY` or `$SSH_CONNECTION` is set, the user is not at the Mac's screen.
  For a password or unlock step, ask them to run the command in their terminal and type the password there (sudo prompt, pinentry-curses).
  Never ask for Touch ID, a GUI dialog click, or any other action on the physical Mac.
- When retries or searches take longer than expected, report what you are stuck on and what you are trying next — do not go quiet.
- When the user asks for status, answer with: what is currently running, what is blocking, and what happens next.

## Token Efficiency

### Exploration

- Use `grep`/`find` to locate relevant files before reading them.
  Never read files speculatively.
- In unfamiliar areas, read `design.md` (if it exists) before reading code files.
- For files longer than ~200 lines, read only the relevant line range.

### Avoid redundant reads

- Do not re-read files just written or edited — the tool confirms success.
- On build failure, parse the error message and read only the file(s) it references.
