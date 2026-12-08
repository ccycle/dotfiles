---
name: explain-the-number
description: Before measuring, and before trusting, reporting, or acting on a measured number (a speedup, regression, latency, throughput, token rate, DORA metric, or eval score), decide what result would change the decision, find what limits the number, and rule out that it measured something else. Use whenever a number backs a claim or a decision.
---

# Explain the Number

A number is evidence only when you know what produced it and what it would take to move it.

## Before the run

1. Write the decision the number feeds, and the result that would flip it.
2. Estimate the noise floor: run the same measurement at least twice unchanged.
   When the spread between identical runs is as large as the effect, stop and report that the effect is not measurable yet.

## After the run

1. Name the limiter.
   Ask "why is it not twice as good?" and answer with the resource or code path that bounds it, observed during the run (profile, counters, logs).
   A guess from reading the code is not a limiter.
2. List what else the number could be counting, and rule out each with evidence:
   - failed or erroring runs that finished fast
   - cached, skipped, or short-circuited work
   - code that never ran (wrong build, wrong flag, wrong host)
   - one side of a comparison tuned and the other not
   - a component too small to matter in the total
3. For a comparison between setups (models, agent harnesses, configurations), check that every run did the same task and that the gap holds across repeated trials.

## Report

Keep the run count, the spread, and the limiter next to the number.
A number without them is reported as anecdotal.

## Sources

Adapted (rewritten, not copied) from the `explain-the-number` principle in [cursor/plugins pstack](https://github.com/cursor/plugins/tree/main/pstack) (MIT).
