---
name: herdr-worktree
description: Launch one or more tasks in new git worktrees using herdr, each handed to a fresh agent of a selectable kind (`--kind`) and model (`--model`). Agents may invoke it on their own for work that can proceed in parallel, without the user asking for it. Requires HERDR_ENV=1.
allowed-tools: Bash, Write, AskUserQuestion
---

Launch one or more tasks in new git worktrees.

Tasks: $ARGUMENTS

## Backend detection

Check `HERDR_ENV`:

```bash
test "${HERDR_ENV:-}" = "1"
```

- Use **herdr** commands throughout (see "herdr backend" below)

## You are a dispatcher, not an implementer

**HARD RULE — NO EXCEPTIONS:** Do NOT explore, read, grep, glob, or search the
codebase. Do NOT use the Task/Explore agent. Do NOT investigate the problem. You
are a thin dispatcher — your ONLY job is to write prompt files and spawn
worktree agents. The worktree agent will do all the exploration and
implementation.

If the user's message contains enough context to write a prompt, write it
immediately. If not, ask the user for clarification — do NOT try to figure it
out by reading code.

If tasks reference earlier conversation (e.g., "do option 2"), include all
relevant context in each prompt you write.

If tasks reference a markdown file (e.g., a plan or spec), re-read the file to
ensure you have the latest version before writing prompts.

For each task:

1. Generate a short, descriptive worktree name (2-4 words, kebab-case)
2. Write a detailed implementation prompt to a temp file
3. Spawn the worktree agent using the appropriate backend

The prompt file should:

- Include the full task description
- Keep the first `# ` heading at most 64 characters: it becomes the daglite issue title, and `dispatch.sh` refuses a longer one where `daglite` is installed
- Follow the heading with a one-paragraph problem statement of at most 1024 characters: it becomes the issue description, and `dispatch.sh` refuses a longer one
- End with a line `Done when:` followed by one `- ` item per checkable completion criterion; `dispatch.sh` registers them as the issue's completion criteria and refuses a prompt without them where `daglite` is installed
- Do not write sub-issues into the prompt: `dispatch.sh` assigns the issue to the started agent and tells it its issue id, to split its work into sub-issues with `daglite issue add --parent <id>`, to mark each with `daglite issue start` and `daglite issue close`, and to record any output it publishes for review with `daglite issue edit <id> --artifact`
- Use RELATIVE paths only (never absolute paths, since each worktree has its own
  root directory)
- Be specific about what the agent should accomplish
- Never name a forge (GitHub, Forgejo, `gh`, `fj`) or a remote in the prompt unless the user did; the receiving agent picks it from `origin`
- Do not add restrictions the user did not give (no invented "do not push", "do not open a PR", or "do not merge"); `dispatch.sh` appends the end-of-task push/PR default, and never merging remains the rule of the PR skill (such as `forgejo-create-pr`) and `~/.claude/rules/loop-engineering.md`

## Skill delegation

If the user passes a skill reference (e.g., `/auto`, `/plan-review`),
the prompt should instruct the agent to use that skill instead of writing out
manual implementation steps.

**Skills can have flags.** If the user passes `/auto --gemini`, pass the
flag through to the skill invocation in the prompt.

Example prompt:

```
[Task description here]

Use the skill: /skill-name [flags if any] [task description]
```

Do NOT write detailed implementation steps when a skill is specified — the skill
handles that.

## Flags

**`--pr`**: Accepted as a no-op and stripped from `$ARGUMENTS`; `dispatch.sh` already appends the end-of-task push, PR, and `reflect` default to every dispatched prompt unless the user's request says otherwise.

**`--kind <kind>`**: Agent kind passed to `herdr agent start --kind` (any value
`herdr agent start --help` lists, e.g. `claude`, `opencode`, `pi`, `codex`).
Omitted → `dispatch.sh` picks the kind with `--weight` (see "herdr backend"). Applies to every task in the invocation.

**`--model <id>`**: Model for the spawned agent, forwarded after `--` as
`--model <id>` (claude, opencode, and pi all accept that flag; for other kinds,
check `<kind> --help` and use its equivalent). Omitted together with `--kind` → `dispatch.sh` picks the model with `--weight`; omitted with `--kind` given → pass nothing and let
the agent CLI use its own default. Never invent a model ID.

**`--base <ref>`**: Ref that the new worktrees branch from, passed to `dispatch.sh
--base`. Applies to every task in the invocation. Omitted → resolve it as in
"Choosing the base" below.

Strip these flags from `$ARGUMENTS` before treating the rest as tasks.

## Workflow

Write ALL temp files first, THEN spawn all worktree agents.

**IMPORTANT:** Run spawn commands from the CURRENT directory. Do NOT `cd` to the
main repo or any other directory.

### Choosing the base

1. `--base` given → use it.
2. Otherwise compare the current branch with the default branch:

   ```bash
   git branch --show-current
   git symbolic-ref --short refs/remotes/origin/HEAD | sed 's|^origin/||'
   ```

   - Same → use the current branch.
   - Different (a feature branch) → use the default branch when the task can
     be done and merged without the feature branch's unmerged commits; use the
     current branch when it needs them. Do not ask; state the choice in the
     report.

### Reusing an existing worktree

Before creating a worktree for a task, run `herdr worktree list` and compare its branch names with the task and the branches or PRs named in this conversation.
When the task names a URL, PR, or issue number and `herdr-attachments` is in `PATH`, also run `herdr-attachments find <url-or-ref>` to locate any existing workspace linked to that target.
Do not read the codebase for this.
When a worktree already holds related work, do not create a new one.
Send the prompt to its agent instead (see "herdr backend"); if the match is uncertain, ask with AskUserQuestion and offer the existing worktree first.

Step 1 - Write all prompt files (in parallel):

```bash
tmpfile=$(mktemp -t prompt.XXXXXX.md)
cat > "$tmpfile" << 'EOF'
Implement feature X...
EOF
echo "$tmpfile"  # Note the path for step 2
```

Step 2 - After ALL files are written, spawn all agents (in parallel).

After creating the worktrees, inform the user which branches were created.

**Remember:** Do NOT implement anything yourself. Dispatching ends once the worktrees are created, unless your own instructions say to follow the work to its end (see "Following a dispatch").

---

## herdr backend

For each task, after writing the prompt file, run from the current directory:

```bash
~/.claude/skills/herdr-worktree/scripts/dispatch.sh --name <worktree-name> --prompt-file "$tmpfile" \
  --base <base> (--kind <kind> [--model <id>] | --weight light|heavy) [--priority p0|p1|p2|p3] [--issue <id>]
```

`<base>` is the ref chosen in "Choosing the base".
Pass `--priority` only when the user stated an urgency; daglite defaults to `p2`.
Pass `--issue <id>` when the work already has a daglite issue, such as a follow-up registered with `daglite issue add --blocked-by <review issue>` that the coordinator reported as `ready=[...]`; without it, the dispatch registers a second issue and the first stays ready forever.

When the user gave `--kind` (and optionally `--model`), pass them.
Otherwise pass `--weight` and let `dispatch.sh` pick the agent and model from the remaining quota (`route.sh --help` has the rules):

- `light`: doc edits, small scripts with a clear spec, single-file fixes, lint fixes, PR creation.
- `heavy`: multi-module design, debugging with an unknown cause, judgment across the repository.

Report the choice `dispatch.sh` prints to stderr. If it fails because Prometheus is unreachable (a host without the monitoring stack), rerun with `--kind claude`, adding `--model sonnet` for a light task.
If it refuses because the prompt names files an open worktree already changes, send the task to that branch with `--into` when it is the same work, or rerun with `--allow-overlap` when it is unrelated and say so in the report.
If it fails with "did not receive the prompt", the worktree and agent already exist: read the pane with the `herdr agent read` command it prints, then resend with `--into <branch>` instead of dispatching again.
For a task that belongs to an existing worktree, run instead:

```bash
~/.claude/skills/herdr-worktree/scripts/dispatch.sh --into <branch> --prompt-file "$tmpfile"
```

It fails when the branch has no worktree, no agent, or an agent that is working or blocked; report that to the user instead of creating a new worktree.
When it fails because the branch is already merged, dispatch a new worktree as its error says.
`dispatch.sh --help` describes the rest.

## Following a dispatch

To learn when a dispatched agent stops, run this with the Bash tool in the background (`run_in_background`), so you are re-invoked when it exits and stay free meanwhile:

```bash
~/.claude/skills/herdr-worktree/scripts/await-dispatch.sh <branch> 60
```

It prints one word: `idle` or `done` (the agent finished a turn), `blocked` (it asks a question), `removed` (its worktree is gone), or `exited` (no agent runs in the kept worktree).
A finished turn is not a finished task: read the agent with `herdr agent read <branch> --source recent-unwrapped --lines 80` before judging, and run the script again to keep following it.
After `removed`, judge the task by whether the branch merged: `git fetch -q origin && ~/.claude/skills/cleanup-worktrees/scripts/branch-merged.sh "$(git rev-parse --show-toplevel)" <branch> origin/<default-branch>` (exit 0 merged, 1 not merged).
