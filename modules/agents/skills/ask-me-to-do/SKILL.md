---
name: ask-me-to-do
description: When you need something from the user — a decision, or an action only they can perform (GUI clicks, physical steps, interactive auth, reading a private dashboard) — minimize their cognitive load instead of asking an open-ended plain-text question. Use when an irreversible or security-sensitive decision needs the user's confirmation, or when you need them to execute something your tools can't reach and report the result back. Not for next steps that are clearly needed: take those.
---

# Ask Me To Do

Whenever you need something from the user, never leave it as an open
plain-text question when a narrower form is available. There are two
distinct situations, and each has its own narrow form.

Neither applies to a next step that is clearly needed (investigating a
problem, following up approved work, opening a PR for an implied fix): do it
and report, per "Proceed, then explain" in `~/.claude/rules/loop-engineering.md`.

## 1. Decision needed (a "Confirm first" action only)

Only the actions listed under "Confirm first" in `~/.claude/rules/loop-engineering.md` need a decision from the user.
For any other uncertainty, choose the option you recommend and report it.

Before asking, fetch the latest state yourself: re-read the files, re-run
the commands, or re-query the service the decision depends on. Never ask
from memory or from an earlier turn's output; the state may have changed
since. Skip the question entirely if the fresh state already settles it.

Then use the interactive question tool (AskUserQuestion), never plain text:

- Make each question readable on its own: the user may see only the
  question dialog, not your earlier messages. State what is being decided
  and why it must be decided now, in one line each.
- Put the freshly fetched facts the choice hinges on (value, output, status,
  and when you fetched it) in the question text, so the user decides from
  current state without re-checking.
- Short, self-contained title per question.
- Concrete, mutually exclusive options. Each option's description says what
  changes if it is chosen and whether that is reversible.
- Your recommended choice first, labeled `(Recommended)`, whenever you have
  one.
- Always add `Explain first` as the last option, described as "Write a
  report on this question, then ask again." This leaves at most three real
  options.
- Rely on the tool's built-in free-form escape — don't add your own "other"
  option. `Explain first` is not an "other" option; it is required.

If the user picks `Explain first`, write a report with the
[html-report](../html-report/SKILL.md) skill covering the background, what
each option leads to, and why you recommend one. Then fetch the latest
state again and re-ask the same question, minus any option the report
showed to be wrong.

Batch every question you can currently ask into one round rather than
asking one at a time and waiting between each.

## 2. Human-only action needed (something your tools can't do)

This is delegation, not a question — GUI clicks, physical steps,
interactive auth, reading a private dashboard, anything outside your tool
reach. Structure it to minimize the user's effort and the room for error:

- Give the **exact** action: a copy-pasteable command, or a precise,
  minimal instruction ("click X", "run: `...`") — never a vague
  description like "check whether service Y is up."
- State exactly what you need back:
  - If the possible results are enumerable, present them as
    AskUserQuestion options (e.g. "did it say active or failed?").
  - If the result is inherently free text (command output, an ID, an
    error message), ask for exactly that one piece of information —
    nothing more.
- Before asking whether a delegated action finished, measure the state yourself
  (the file, rbw item, commit, or tab output the action would change) and put
  what you measured in the question; ask only when the measurement cannot settle it.
- If it is a shell command the user should run in this session, suggest
  they prefix it with `!` so the output lands directly back in the
  conversation instead of being manually copy/pasted. Inside Herdr, use
  [herdr-tab-handoff](../herdr-tab-handoff/SKILL.md) instead.
- Do the interpretation yourself once the raw result comes back — never
  ask the user to summarize or judge it on your behalf.

## Rules

1. Never pose an open-ended free-text question when a structured choice
   covers it.
2. Fetch the latest state before every decision-type question, and state
   it in the question.
3. Every decision-type question goes through AskUserQuestion, readable
   without the preceding conversation, with a recommended option first
   whenever you have one and `Explain first` last.
4. Every delegated action is a concrete, minimal, copy-pasteable
   instruction — never vague.
5. Ask for the smallest possible piece of information back — a choice, a
   yes/no, or one specific value — never "tell me what happened."
6. Batch what you can ask now into one round; don't drip questions one at
   a time when several are already answerable.
7. If the question tool is unavailable, fall back to a numbered
   plain-text question, still narrow and with the recommendation marked,
   and wait for the reply.
