---
name: design-doc
description: Create or update a per-module design.md capturing design intent that code cannot express (rationale for structure, non-goals, rejected alternatives, trade-offs). Use when designing a new module or feature, or when a design decision is made that code alone cannot convey.
---

# Design Doc

## Overview

Maintain one `design.md` per module or feature, placed in the same directory as the code it describes. It is a living document describing the _current_ design intent — not an append-only decision log (ADR). When a decision changes, rewrite the affected section in the same commit as the code change.

`design.md` complements the Documentation Placement Principle: code carries its own constraints through names, types, assertions, checks, and tests (no comments); `design.md` carries only intent that no code location can express.

## When to Create or Update

Create or update a `design.md` when:

- Creating a new module whose structure is not self-evident.
- Choosing between alternatives where the rejected option should be recorded to prevent re-litigating it later.
- A constraint spans multiple files and no type, assertion, check, or test can enforce it.
- A decided change contradicts an existing `design.md` — update it in the same commit.

Do NOT create one when:

- The module is trivial and its structure is self-evident.
- The content is about one specific code location — encode it there (name, type, assertion, check, or test) instead.

## Template

```markdown
# <Module> Design

## Purpose

What problem this module solves. One short paragraph.

## Non-Goals

What this module deliberately does not do. Explicit bullet list —
this is the basis for detecting out-of-scope changes in review.

## Why This Structure

Rationale for the shape of the code: why the files/boundaries are
divided this way.

## Rejected Alternatives

What was considered and why it was not chosen. Code can never
express this; it is the highest-value section.

## Unenforced Constraints

Only constraints that no type, assertion, check, or test can enforce,
each with the reason it cannot be enforced. Encode every other
constraint instead.
```

Omit sections that would be empty. Keep the whole file short — a `design.md` that is not read is worse than none.

## Rules

- Keep it code-agnostic: no line numbers, no `file:line` references.
- Do not restate function signatures, option names or values, or file inventories — the code already says these.
- Before adding rationale or a rejected alternative, grep the same `design.md` for that fact; never close a section with a sentence that only cross-references or restates what another section already records.
- Every statement must survive a mechanical refactor (rename, reorder, restructure) unchanged. If it would not, encode it in the code at the relevant location.
- Write in English (LLM-facing document).
