---
name: build-the-lever
description: Build the smallest rerunnable script, codemod, generator, or check instead of doing non-trivial edits or checks by hand. Use when work spans multiple places or must be re-verified later.
---

# Build the Lever

The bar is triviality, not repetition.
Skip the tool only for a couple of obvious edits; anything else gets one.

## Steps

1. Do the first unit by hand so you know what correct looks like.
2. Write the smallest script that does the remaining units or proves the result.
   A single file in the scratchpad is enough; never a framework.
3. Rerun it on the unit you did by hand and confirm it produces the same result.
4. Make it safe to rerun: a second run changes nothing and reports nothing new.
5. When you delegate in parallel instead, write the recipe and the check as one skill or prompt file the delegates read but do not edit.
   A deterministic script beats parallel agents whenever one exists.

## Output

Applying this skill leaves a file behind.
No script, codemod, generator, or check in the work means the skill was not applied.
Name it in the report as the reviewer deliverable, with the command that reruns it.
Commit it only when the work or its check outlives the session.

## Sources

Adapted (rewritten, not copied) from the `build-the-lever` principle in [cursor/plugins pstack](https://github.com/cursor/plugins/tree/main/pstack) (MIT).
