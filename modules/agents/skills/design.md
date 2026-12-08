# Agent Skills Linking Design

## Purpose

Expose every skill in this directory to agent tools that read skills from
fixed locations under `$HOME` (Claude Code, Pi), while keeping each skill's
canonical source in this git checkout so it stays editable in place.

## Why This Structure

One symlink per skill, rather than a single symlink for the whole target
directory, so a sibling repo can add its own skills into the same target
directory without fighting for ownership of it.

The per-skill links are made by a home-manager activation script that lists
the skills in the main checkout (`custom.dotfiles.dir`) when it runs, not by
`home.file` entries. A `home.file` list has to be enumerated at evaluation
time, and the only directory a pure evaluation can enumerate is the flake
source being rebuilt. That source is a worktree whenever the rebuild runs from
one, while every link target must point into the main checkout. The two
disagree: a worktree behind main silently dropped the skills it lacked, and a
worktree ahead of main linked a skill the main checkout does not have yet.
The activation script reads the same checkout the links point into, so the
list and the targets cannot diverge.

The script runs after `linkGeneration`. Home Manager removes only links whose
target is inside its own store generation, so links pointing straight into the
checkout are never cleaned up by it; the script prunes its own dangling links
instead and leaves every other entry alone, which is what lets a sibling repo
share the directory.

## Rejected Alternatives

A single directory-wide out-of-store symlink (`~/.claude/skills` pointing
straight at this checkout) was tried and abandoned. It creates a failure mode
that is invisible until it silently defeats every future update:

Home Manager's own collision check compares each new per-skill symlink's
_target_ against whatever already sits at the corresponding path under
`$HOME`. If the whole `~/.claude/skills` directory is itself a leftover
symlink into this checkout, then every per-skill path under it already
resolves — via that stale outer symlink — to the exact same file the new
generation would link to. The comparison sees identical content and skips
the update as a no-op. This isn't a one-time skip: the stale outer symlink
is never replaced, so every subsequent activation repeats the same false
"no-op" verdict indefinitely. Worse, any tool that treats
`~/.claude/skills/<name>` as its own private, writable copy (e.g. an
installer doing a backup-then-replace on skill files) ends up mutating the
live checkout through that stale link without knowing it.

The guard activation script does not try to distinguish a legitimately
stale symlink from a malicious or unexpected one — it only enforces the
invariant this design depends on: the two target directories must be real
directories, never symlinks themselves, so that per-skill entries inside
them are the only symlinks Home Manager ever needs to reconcile.

A list built with `builtins.readDir` over an impure path (`--impure`, or a
`path:` input) would also fix the mismatch, but comin deploys with pure
evaluation (see [the comin design](../../comin/design.md)), so it was ruled out.

## Constraints

The guard must run before Home Manager's own link-collision check, or the
same masking failure mode reappears — a later fix has no effect once the
check has already concluded "nothing changed."
