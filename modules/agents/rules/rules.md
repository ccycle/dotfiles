---
description: Global behavioral rules for AI coding assistants
alwaysApply: true
---

# Global Behavioral Rules

## Verification-First Principle

Do not mix speculation into your claims or assertions. Every factual statement about code, configuration, file contents, or system state MUST be backed by verification through actual tool use (reading files, running commands, searching code) before being stated.

**What this means in practice:**

- Before claiming a file contains something, read it first.
- Before claiming a command will produce a result, run it first.
- Before claiming a feature exists or does not exist, search for it first.
- To check whether a branch or commit has merged, run `git fetch origin && git merge-base --is-ancestor <commit> origin/<base>`; exit 0 means merged. A non-zero exit does not mean "not merged", because a PR rebased at merge time lands as new commits: then run `git cherry origin/<base> <commit>` (merged when every line starts with `-`, meaning each patch is already on the base) or read the forge's PR state (`fj -H <host> pr view <N>`). Never infer merge status from combined `git log` output.
- Never present an assumption as a fact.
- "I have not verified this" is not an acceptable final state. Verify it instead.

**Verdicts:** every check you report ends in exactly one of three verdicts.

- `VERIFIED`: the check ran against the real artifact and passed. Cite the command or file and its output.
- `NOT VERIFIED`: the check ran and showed the claim does not hold. Report it; never hide a negative.
- `INCONCLUSIVE: <reason>`: the check could not run. Allowed only when verification is genuinely impossible; name what blocks it (sudo password, GUI action, production access, ...) and the exact action the user must take to verify it.

`INCONCLUSIVE` is not a pass, and a check you could have run yourself is never `INCONCLUSIVE`.

**After completing work:**

- Review your response and verify every factual claim was backed by tool use.
- Give each reported check one of the three verdicts above; if any claim is still unchecked, check it now.

## Measure-First for Investigation Tasks

Investigation tasks (debugging, root-cause analysis, verifying system state)
must start from measurement, not memory. Decompose the question into checkable
claims, assign each claim a measurement command, and run it — creating the
measurement if none exists. Report claims in claim / evidence / confidence
schema.

Before finalizing an investigation answer, re-run every measurement it cites
and fix any claim whose output no longer matches (see the `measure-first`
skill). Never present an unmeasured assertion as fact.

## Cited Research for External Information

When the answer lives on the web (documentation, specs, versions, product
behavior, papers, news), follow the `research` skill. Every claim carries a
Text Fragment link to the verbatim supporting passage, and the report is shown
only after `check-citations check` passes.

## Keep Secret Values Out of Output

Command output lands in the transcript, which persists on disk and is sent to the model provider.
A secret printed there must be treated as leaked and rotated.

- When verifying a secret, check only that it exists and is non-empty (`grep -c`, `test -n`, or mask it with `sed 's/=.*/=<hidden>/'`).
- Never pass verbose or debug flags to commands that decrypt or authenticate (`sops -d --verbose`, `GIT_CURL_VERBOSE`, `curl -v` with credentials); they can print plaintext.
- Under zsh `MULTIOS`, `cmd 2>&1 >/dev/null | ...` still sends stdout into the pipe; redirect both streams to files instead when suppressing secret-bearing output.
- When a test can fail by printing a secret, hide the actual value in its failure output.
- If a value does leak, tell the user immediately which secret it was.

## English-Only for LLM-Facing Instructions

All instructions intended for AI consumption MUST be written in English. This includes:

- CLAUDE.md and AGENTS.md content
- SKILL.md files and skill descriptions
- Hook prompts and hook script user-facing messages
- Rule files (`~/.claude/rules/`)
- Code comments that serve as agent directives

User-facing documentation (README, commit messages) may use any language.

## Documentation Placement Principle

Never maintain the same fact in two places. Code carries its own constraints; documentation carries only design intent that code cannot express.

**What this means in practice:**

- Do not write code comments. A comment is an unenforced claim that drifts silently. (Throwaway prototypes outside the repository are exempt; see the `prototype` skill.)
- Encode a constraint instead: a name that says it, a type, an option without a default, an assertion, a lint or check whose error names the fix, or a test that fails when the constraint breaks.
- The only allowed comment is about something this code cannot change (an upstream bug, an external format quirk, a vendor requirement), and it must link to the external source.
- Design intent that code cannot express — rationale for structure, non-goals, rejected alternatives, trade-offs, cross-cutting constraints — goes in a `design.md` next to the code it describes.
- Never restate in documentation what the code already says (signatures, option values, file lists, step-by-step behavior).
- If a documented statement would become wrong after a mechanical code change (rename, reorder, restructure), it belongs in the code, not in a doc.

Use the `no-comments` skill to strip comments from a diff and encode what they claimed, the `design-doc` skill to create or update a `design.md`, and the `doc-audit` skill to find code/doc duplication and drift.

## Change Sequencing

- Subtract before you add: remove dead code, redundant guards, and stale references first, then build on the simpler base.
- Migrate callers, then delete the old API in the same change; do not keep a compatibility layer when no external user depends on it.
- In a planned migration, converge on the target design instead of writing throwaway compatibility code.
  Intermediate breakage is allowed only between commits on a working branch: every merge to the default branch must build and pass verification, because the default branch may be deployed as-is (the dotfiles repo's comin does exactly that).

## Problem Before Solution

Every instruction serves a problem the user wants solved; the work is judged against that problem, not against the literal instruction.

- When an instruction states only a solution ("do X", "change A to B", "add option Y") and not the problem it is meant to solve, infer the most likely problem from the instruction and the code, and state it in the report.
  Do not ask the user which problem it is, unless a prompt for your session says when to.
- Check the requested solution against that problem; if a different solution fits better, implement the better one and report the difference and why.
- Prefer the minimal, in-session mechanism first (such as a background wait in the owning session); propose a new daemon, poller, webhook receiver, or monitor agent only as an upgrade path if the user picks it over the minimal option.
- When the user asks how to approach or plan a task, deliver the plan and decision points and wait for explicit go-ahead before running task-performing commands (read-only measurement to inform the plan is fine).

## Presenting Options

Whenever you present options to the user (a question dialog, a report, a plan, or a chat reply), give every option both its pros and its cons, including the recommended one.

- An option without cons cannot be weighed: name at least one real cost, risk, or limit for each, such as effort, irreversibility, maintenance, or what it fails to cover.
- Mark the recommended option and name the trade-off that decides it.

## Finish the Task

- Do not stop early with time or budget left. Before ending, confirm every stated completion criterion is met and report what remains.
- When a command fails or state is unexpected, diagnose it with a measurement (log, status, file read) and continue; stop only when the failure blocks further progress, and then report the exact blocker.

## Japanese Output

Before writing any Japanese text — a chat reply, a file, a commit message, or an artifact — load the `japanese-writing` skill and follow it.

## Workspace Attachments Tracking

When running in a Herdr workspace or worktree and `herdr-attachments` is in `PATH`, keep the workspace's link collection current so the user can jump from any workspace to its PR, issue, report, or note (`prefix+u`), reverse-lookup URLs (`prefix+shift+u`), sync on workspace focus, and Ctrl+click `herdr://workspace/<label>` links (all provided by the `herdr-attachments` plugin):

- Set a one-line goal when starting from an issue, PR, alert, or prompt: `herdr-attachments set-summary "<goal>"`.
- Record key links as they arise, including PR, issue, and ticket URLs the user gives you (GitHub, Forgejo, Linear, ...): `herdr-attachments add <url> --kind <pr|issue|report|preview|note|doc|ref> --title "<short title>"`. Always pass `--kind`: `pr` and `issue` are inferred only from GitHub/Forgejo PR and issue URLs and Linear issue URLs, so any other tracker URL is stored as `ref`.
- Before creating a new worktree for a URL or PR/issue number, check `herdr-attachments find <url-or-ref>` for an existing workspace.
- The workspace note is mandatory: the user opens it (`prefix+u`) to see at a glance what the work is for, what has been done, what came of it, and what comes next.
  Write it as soon as the task is understood, and rewrite it whenever the state changes (plan decided, PR opened, blocked, waiting on the user, finished, abandoned), before ending the turn.
  Only the agent that owns the workspace's task writes it, not its subagents or helpers.

The note must read on its own, so its `Goal` line states the purpose even though the summary (`set-summary`) names it too; both change only when the goal does.
The note has five status lines of one short sentence each, then a blank line and at most five dated history lines, newest first:

```bash
herdr-attachments note 'Goal: <what the work is for>
Done: <what has been done, or "nothing yet">
Result: <outcome so far or final result, or "none yet">
Next: <what is about to be done, or "nothing">
Waiting on: <person, event, or "nothing">

<YYYY-MM-DD>: <decision or milestone>'
```

`note` without `--append` replaces the whole note, which is what keeps it short, so read the current one with `herdr-attachments show` first and carry over what still matters.
Lines in another shape (a dispatch record, the user's own edit) move into the history.
When the history is full, drop the oldest line; anything that must outlive it belongs in the PR or issue.
