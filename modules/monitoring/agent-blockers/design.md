# Agent Blockers Design

## Purpose

Show where coding agents wait on a human or get denied, so the allowlists and hooks that cause the most prompts can be fixed first, and show how many herdr agent panes are blocked, working or idle.

## Why This Structure

- **A user LaunchAgent reads state that already exists.**
  herdr reports each pane's status (`herdr agent list`), Claude Code writes a `permissionDecision` on every tool result, and Antigravity logs denied calls in its transcript.
  Reading these needs no change to the harnesses, their settings or their hooks.
- **The collector runs every minute.**
  A blocked pane usually waits minutes, so a daily run would miss most of them; one run over a day of transcripts took 0.28s on 2026-12-11.
- **Counts cover a trailing 24h window, as gauges, not counters.**
  The source transcripts are deleted after about 30 days (the oldest on disk on 2026-12-12 was 29 days old), so a counter summed over the files would drop whenever one aged out, and Prometheus would read each drop as a reset.
- **Labels carry only a tool name, a command name and a fixed reason code.**
  Commands, file paths, terminal titles and working directories can hold secrets or private names, so the command label keeps only the program's base name, and anything that is not a plain name becomes `other`.
- **`AskUserQuestion` counts as `outcome="question"`, apart from permission asks.**
  The agent chose to ask; no allowlist change removes that wait, and it would otherwise top the bottleneck ranking (53 of the day's asks on 2026-12-11).
- **herdr being unreachable is explicit.**
  `herdr_up` is 0 and `herdr_agents` is absent, rather than reporting zero blocked agents.

## Non-Goals

- Antigravity's approved prompts: its transcript records only calls that were denied or timed out.
- opencode and pi permission prompts: where they record them has not been examined.

## Rejected Alternatives

- **Reusing the reflect skill's `human-decisions.sh`.**
  It prints one transcript's decisions without timestamps, and adding a column would change the output that skill reads.
- **Emitting metrics from a PreToolUse hook.**
  It would need a change to every harness's settings, and the hook runs before the permission decision, so it cannot see whether a rule, the classifier or the user decided.
