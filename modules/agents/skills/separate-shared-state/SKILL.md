---
name: separate-shared-state
description: When several actors (parallel agents, herdr worktrees, subagents, cron jobs, services) might write the same file, branch, key, stash, or state directory, give each actor its own target first and merge only where the state is read; add a lock only when one shared writer is a real invariant. Use when designing parallel work, background jobs, or anything two sessions could run at once.
---

# Separate Shared State

Concurrency bugs between agents are usually a design choice, not bad luck.
Remove the sharing before you try to coordinate it.

## Steps

1. List every write target the actors touch: files, branches, keys, stash entries, state directories, ports.
2. For each target, ask whether the actors need one shared object or are each publishing an independent fact.
   Two actors writing their own field into the same `state.json` still share one object.
3. Default to separation: one file, key, branch, worktree, or directory per actor, named by the actor.
   Readers merge the pieces when they read.
4. Serialize only when a single shared target is a true invariant (one deploy at a time, one lock on a port).
   Then enforce it in structure: a lockfile with stale-lock detection, a single writer process, sequential phases, or compare-and-swap.
   A sentence in a prompt asking agents to take turns is not concurrency control.

## Check

Run the two actors at once (or simulate it) and confirm neither overwrites the other.
If the design needed a lock, confirm a crashed holder does not block the next run forever.

## Sources

Adapted (rewritten, not copied) from the `separate-before-serializing-shared-state` principle in [cursor/plugins pstack](https://github.com/cursor/plugins/tree/main/pstack) (MIT).
