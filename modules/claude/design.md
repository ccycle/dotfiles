# Claude Code Design

## Settings Layering

The tracked [settings.json](settings.json) is passed to Claude Code with `--settings` by the `claude` wrapper in [home.nix](home.nix). `~/.claude/settings.json` is not managed: Claude Code owns it and writes `/model`, `/config` and permission choices there.

Claude Code merges the `--settings` layer on top of the user file, so tracked values win over runtime ones and nothing is regenerated or merged at activation.

## Rejected Alternatives

- Out-of-store symlink for `~/.claude/settings.json` (the previous design): Claude Code writes through the symlink, so `/model` added `"model"` and reordered `autoMode.allow` in the tracked file. That dirtied the main checkout and blocked fast-forwards and comin deploys.
- Activation-time merge of the tracked file into a real `~/.claude/settings.json`: needs stale-key handling when a key is removed from the tracked file.
- Managed settings under `/Library/Application Support/ClaudeCode`: needs root and makes the tracked values non-overridable by project settings.

## Trade-offs

- Edits to the tracked file reach Claude Code on the next rebuild (the wrapper points at the Nix store copy, which exists in every profile, including those with no `custom.dotfiles.dir`), not live.
- Only the wrapped `claude` on `PATH` reads the tracked file. A Claude Code binary launched some other way (an IDE extension, the desktop app) sees only `~/.claude/settings.json`.
- A runtime write that conflicts with a tracked key is silently overridden by the tracked value; change the tracked file to change it.

## rm Guard Decisions

The rm guard answers `allow` only for a single plain `rm` command, because a hook `allow` skips every other permission check for the whole command line.
A compound command whose every `rm` target resolves to a literal path inside a temporary directory or the current herdr worktree gets no decision, so the allow rules and the auto mode classifier judge the other segments.
Anything the guard cannot resolve statically (command substitution, undefined variables, multi-line scripts, `rm` behind `xargs`, `find -exec` or `sudo`) stays `ask`.

## Trade-offs of the Heredoc Rule

Heredoc bodies are treated as data by both the rm guard and the secret hook, except when the line also names a shell or `eval`, `source` or `.`.
A heredoc fed to another interpreter (`python3 - <<EOF`) is not inspected, which matches how neither hook ever covered that interpreter.

## Trade-offs of the Data Argument Rule

The rm guard also treats a whole quoted, expansion-free argument as data when the command that receives it is on a short allowlist of programs that cannot run it as shell. It uses an allowlist, not a list of shell wrappers, because the set of programs that can run their arguments has no end. A missing data program costs one click, but a missing wrapper would hide a real deletion.

- Search patterns (`grep`, `rg`) are data even when piped, because these programs print lines from their input files, not the pattern.
- Filters and substitutions (`jq`, `perl`, `sed`) print their argument's text, so they count as data only when nothing in the command is piped and there is no command or process substitution. Their output then cannot reach a shell in that same command.
- A `perl` or `sed` argument counts as data only if it is a chain of `s`, `y` or `tr` edits with no `e` flag and no `{`. Without that check, `/e`, `@{[ ]}` and `(?{ })` would run code.
- The guard still misses a data program that writes `rm -r` into a file which a later command runs, for example `sed ... > x.sh; ./x.sh`. Writing the file with the Edit tool and then running it has the same gap, and the guard has never covered it.
