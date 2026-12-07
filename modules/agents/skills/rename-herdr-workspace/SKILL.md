---
name: rename-herdr-workspace
description: Rename a Herdr workspace label from its kebab-case slug (e.g. `setting-json-formatter`) to a human-readable label (e.g. `Setting JSON formatter`). Use when the user asks to make a workspace name readable, or invokes /rename-herdr-workspace. Requires HERDR_ENV=1.
disable-model-invocation: true
allowed-tools: Bash, AskUserQuestion
---

# Rename Herdr Workspace

Turn a Herdr workspace label into a human-readable label with
`herdr workspace rename`. Only the display label changes; the git branch and
the worktree directory keep their names.

New label (optional): $ARGUMENTS

## Backend check

```bash
test "${HERDR_ENV:-}" = "1"
```

If it fails, say you are not running inside Herdr and stop.

## Resolve the target workspace

Default to the calling workspace:

```bash
herdr workspace get "$HERDR_WORKSPACE_ID"
```

If the user names a different workspace, resolve its id from
`herdr workspace list` by label or id. Never derive ids from sidebar order.

## Choose the label

- `$ARGUMENTS` is non-empty → use it verbatim.
- Otherwise derive a label from the current label, the branch
  (`git branch --show-current`), and the worktree directory name. Expand
  abbreviations, fix obvious typos, and keep well-known acronyms uppercase
  (`CI`, `PR`, `JSON`, `API`, `SSH`, `URL`). Example:
  `reame-herdr-workspace` → `Rename Herdr Workspace`.
- If the label is already human-readable, report that and stop.
- Without an explicit name, confirm the proposal with AskUserQuestion: put the
  derived label first and a plain title-case alternative second. Apply the
  recommended option when the user picks it.

## Rename

```bash
herdr workspace rename "$HERDR_WORKSPACE_ID" "<new label>"
```

Quote the label; Herdr accepts spaces.

## Verify

```bash
herdr workspace get "$HERDR_WORKSPACE_ID"
```

The `label` field must equal the new name.
