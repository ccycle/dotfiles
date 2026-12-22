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

## Local Model via Ollama's Anthropic API (`claude-local`)

Ollama 0.40.22 serves `/v1/messages` natively (messages, streaming, tools, thinking), so Claude Code reaches the local server through environment variables and needs no translation proxy. Verified on 2026-12-17 against the running server with Claude Code 2.1.337: both a `-p` reply and a `Read` tool call through `http://llm.mac-mini-m4-pro.internal` succeeded.

`claude-local` in [home.nix](home.nix) is a sibling of the cloud `claude` wrapper. It:

- unsets `ANTHROPIC_API_KEY` so a cloud key cannot be sent to the local server;
- sets `ANTHROPIC_BASE_URL` to the catalog's `provider.baseURL` without its `/v1` suffix (Claude Code appends `/v1/messages`);
- sets `ANTHROPIC_AUTH_TOKEN=ollama` (Ollama ignores the value, Claude Code requires non-empty auth);
- sets `ANTHROPIC_MODEL` and `CLAUDE_CODE_MAX_CONTEXT_TOKENS` from the catalog's `codingAgentModel` and that model's `contextLength`, which removes Claude Code's 1M-token assumption for an unrecognized id;
- keeps the same `--settings` layer as `claude`.

The default `claude` wrapper is unchanged, so cloud Claude Pro/Max auth and sessions are untouched.

Trade-offs and limits:

- A translation proxy (LiteLLM or claude-code-router) was rejected: the native endpoint removes a daemon, a config file, and a failure mode.
- Ollama does not implement `/v1/messages/count_tokens`, prompt caching, `tool_choice`, or `metadata`; `claude -p` tolerated the missing count endpoint, but token counts and caching differ from Anthropic.
- Claude Code's auto-mode classifier warns that it is not compatible with a non-Anthropic gateway; permission prompts remain the fallback.
- `claude-local` still loads the tracked settings, so OTel metrics reach the monitoring stack. Local turns carry no subscription `rate_limits`, so the statusline quota file in [claude-statusline.sh](../token-usage/claude-statusline.sh) is not rewritten.
- The local model lineup and memory limits live in [the LLM server design](../llm-server/design.md).

## rm Guard Decisions

The rm guard answers `allow` only for a single plain `rm` command, because a hook `allow` skips every other permission check for the whole command line.
A compound command whose every `rm` target resolves to a literal path inside a temporary directory or the current herdr worktree gets no decision, so the allow rules and the auto mode classifier judge the other segments.
Anything the guard cannot resolve statically (command substitution, undefined variables, multi-line scripts, `rm` behind `xargs`, `find -exec` or `sudo`) stays `ask`.

## Trade-offs of the Heredoc Rule

Heredoc bodies are treated as data by both the rm guard and the secret hook, except when the line also names a shell or `eval`, `source` or `.`.
A heredoc fed to another interpreter (`python3 - <<EOF`) is not inspected, which matches how neither hook ever covered that interpreter.

## Trade-offs of the Data Argument Rule

The rm guard treats a whole quoted, expansion-free argument as data when the command that receives it cannot run it as shell. One tokenizer in [shell_text.py](hooks/shell_text.py) makes that call, because it keeps raw-text spans that the later `rm` count depends on. An earlier second parser in the guard drifted from it: it read `#` in the middle of a word as a comment and dropped the rest of the line. The rule uses an allowlist of data positions, not a list of shell wrappers, because the set of programs that can run their arguments has no end. A missing data position costs one click, but a missing wrapper would hide a real deletion.

- Search patterns (`grep`, `rg`), commit messages, and the value of a message flag (`--body`, `--title`, `-m`) on any command are data even when piped, because the program does not print them as a runnable line.
- Printers, filters and substitutions (`echo`, `printf`, `jq`, `perl`, `sed`) print their argument's text, so they count as data only when nothing in the command is piped.
- Nothing counts as data when the command has a command or process substitution, or when a command that is not a data program names a shell, `eval`, `source`, `ssh` or `parallel` anywhere in its words. Those can run text from elsewhere in the same command line.
- A `perl` or `sed` argument counts as data only if it is a chain of `s`, `y` or `tr` edits with no `e` flag and no `{`. Without that check, `/e`, `@{[ ]}` and `(?{ })` would run code.
- A `#` starts a comment only at the start of a word, as in the shell, and the comment ends at its newline, so the next line is still scanned. A quoted multi-line argument is one word, so a newline inside quotes does not end the command.
- The guard still misses a data program that writes `rm -r` into a file which a later command runs, for example `sed ... > x.sh; ./x.sh`. Writing the file with the Edit tool and then running it has the same gap, and the guard has never covered it.

## Deployed Skill Path Guard

[main-checkout-edit-guard.py](hooks/main-checkout-edit-guard.py) also denies edits under the deployed skill directories from a linked worktree of this repository, because those paths are symlinks into the main checkout and a path that does not exist there is silently created as a stray tree.
It shares that hook, not a new one, so it needs no new `settings.json` entry (which could go live before the main checkout has the script) and reaches pi, opencode and Antigravity through the existing adapter.

- The repository is recognized by its `modules/agents/skills` directory, so a consuming flake's or another project's worktree is unaffected.
- The main checkout is excluded: a symlinked skill path stays inside that session's own checkout.
- Limit: only the file tools are checked, not shell redirections.

## New PR Registration Hook

[register-new-pr.py](hooks/register-new-pr.py) runs `herdr-contents sync --force` after a Bash call that runs `fj ... pr create` or `gh pr create`, because a skill step that tells the agent to register the PR was skipped in practice. Sync discovers the branch's PR itself, so the hook does not parse the PR URL out of `fj` or `gh` output, and one path covers both forges.

- Rejected: a `create-pr.sh` wrapper in the forgejo-create-pr skill. It would reach every agent that uses the skill, but an agent that calls `fj pr create` directly bypasses it, which is the same omission the hook exists to stop, and it would not cover `gh`.
- Rejected: wrapping the `fj` and `gh` binaries on `PATH`. It covers every agent, but it changes the CLIs for the user's own shell too and has to track their argument syntax.
- Limit: only Claude Code runs the hook. pi, opencode and Antigravity have only a pre-tool-use adapter ([agent-pre-tool-use.py](hooks/agent-pre-tool-use.py)), so for them the forgejo-create-pr skill keeps its manual [register-pr.sh](../agents/skills/forgejo-create-pr/scripts/register-pr.sh) step.
- `gh pr create --web` creates nothing, so the hook skips it; the open-pr skill keeps its manual sync after the browser step.
- When sync finds no PR, the hook exits 2 so the agent sees the failure and can add the link by hand.
