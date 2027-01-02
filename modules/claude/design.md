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

## Local Model via oMLX's Anthropic API (`claude-local`)

oMLX serves `/v1/messages` natively (messages, streaming, tools, thinking, `/v1/messages/count_tokens`), so Claude Code reaches the local server through environment variables and needs no translation proxy.

`claude-local` in [home.nix](home.nix) is a sibling of the cloud `claude` wrapper. It:

- unsets `ANTHROPIC_API_KEY` so a cloud key cannot be sent to the local server;
- sets `ANTHROPIC_BASE_URL` to the catalog's `provider.baseURL` without its `/v1` suffix (Claude Code appends `/v1/messages`);
- sets `ANTHROPIC_AUTH_TOKEN=omlx` (oMLX ignores the value when auth is disabled, Claude Code requires non-empty auth);
- sets `ANTHROPIC_MODEL` and `CLAUDE_CODE_MAX_CONTEXT_TOKENS` from the catalog's `codingAgentModel` and that model's `contextLength`, which removes Claude Code's 1M-token assumption for an unrecognized id;
- keeps the same `--settings` layer as `claude`.

The default `claude` wrapper is unchanged, so cloud Claude Pro/Max auth and sessions are untouched.

Trade-offs and limits:

- A translation proxy (LiteLLM or claude-code-router) was rejected: the native endpoint removes a daemon, a config file, and a failure mode.
- Claude Code's auto-mode classifier warns that it is not compatible with a non-Anthropic gateway; permission prompts remain the fallback.
- `claude-local` still loads the tracked settings, so OTel metrics reach the monitoring stack. Local turns carry no subscription `rate_limits`, so the statusline quota file in [claude-statusline.sh](../token-usage/claude-statusline.sh) is not rewritten.
- The local model lineup and memory limits live in [the LLM server design](../llm-server/design.md).

## rm Guard Decisions

The rm guard answers `allow` only for a single plain `rm` command, because a hook `allow` skips every other permission check for the whole command line.
Every other `rm` gets no decision, so the deny rules and the auto mode classifier judge it.

- Rejected: answering `ask` for an `rm -r` the guard cannot resolve to a disposable path. A hook `ask` prompts even in auto mode, and it caused 65 of the 76 Bash prompts that reached the user in the 14 days to 2026-12-23, stalling unattended agents.
- Trade-off: a recursive delete outside a disposable path no longer always waits for a human; the classifier can let one through.

## Trade-offs of the Heredoc Rule

Heredoc bodies are treated as data by the secret hook, except when the line also names a shell or `eval`, `source` or `.`.
A heredoc fed to another interpreter (`python3 - <<EOF`) is not inspected, which matches how the hook never covered that interpreter.

## Deployed Skill Path Guard

[main-checkout-edit-guard](hooks/src/bin/main-checkout-edit-guard.rs) also denies edits under the deployed skill directories from a linked worktree of this repository, because those paths are symlinks into the main checkout and a path that does not exist there is silently created as a stray tree.
It shares that hook, not a new one, so it needs no new `settings.json` entry (which could go live before the main checkout has the script) and reaches pi, opencode and Antigravity through the existing adapter.

- The repository is recognized by its `modules/agents/skills` directory, so a consuming flake's or another project's worktree is unaffected.
- The main checkout is excluded: a symlinked skill path stays inside that session's own checkout.
- Limit: only the file tools are checked, not shell redirections.

## One PR per worktree

[one-pr-guard](hooks/src/bin/one-pr-guard.rs) refuses `pr create` when the head branch already has a PR in any state, so each worktree and branch is supervised as one unit and tools can find a task's PR from its branch. It is a PreToolUse guard because herdr has no pre-action hook and never sees shell commands.

- **Switching branches is not refused.** Reusing one worktree for several branches also breaks the mapping (one workspace collected PRs from five branches), so in a linked worktree the guard also checks every branch that worktree has committed on, read from its `HEAD` reflog. Refusing `git switch` and `git checkout` would mean parsing their many forms and would block checking out a PR only to review it.
- The main checkout commits on many unrelated branches over time, so only the head branch is checked there.
- The settings.json wiring skips a missing script: settings.json is deployed from the Nix store while hooks are read from each host's main checkout, and a `python3` exit 2 on a lagging checkout would block every Bash call.
- It fails closed: when the forge cannot be asked, no PR is created.
- Accepted gaps: PRs the user opens by hand or in the web UI, direct forge API calls, and [propose-fix.sh](../llm-server/self-healing/scripts/propose-fix.sh), which runs from launchd outside any agent. PR links added as references are not restricted.

## New PR Registration Hook

[register-new-pr](hooks/src/bin/register-new-pr.rs) runs `herdr-attachments add` after a Bash call that runs `fj` or `gh` `pr create`, and `herdr-attachments sync --force` after `pr merge`, `pr close`, or `pr ready`, because a skill step that tells the agent to register the PR was skipped in practice, and the sidebar badge otherwise kept a stale state until the picker opened. After `pr view`, `pr status`, `pr checks`, or `pr list` it syncs without `--force`, so frequent reads stay within the TTL. Sync only refreshes recorded links ([why](../herdr/attachments/design.md)), so on `pr create` the hook reads the new PR from the command output. `fj` prints only the number, so host and repository come from the `origin` remote of the session's directory.

- Rejected: a `create-pr.sh` wrapper in the forgejo-create-pr skill. It would reach every agent that uses the skill, but an agent that calls `fj pr create` directly bypasses it, which is the same omission the hook exists to stop, and it would not cover `gh`.
- Rejected: wrapping the `fj` and `gh` binaries on `PATH`. It covers every agent, but it changes the CLIs for the user's own shell too and has to track their argument syntax.
- Limit: only Claude Code runs the hook. pi, opencode and Antigravity have only a pre-tool-use adapter ([agent-pre-tool-use](hooks/src/bin/agent-pre-tool-use.rs)), so for them the forgejo-create-pr skill keeps its manual [register-pr.sh](../agents/skills/forgejo-create-pr/scripts/register-pr.sh) step.
- `gh pr create --web` creates nothing, so the hook skips it; the open-pr skill keeps its manual sync after the browser step.
- When the new PR cannot be read or recorded, the hook exits 2 so the agent sees the failure and can add the link by hand.
- Limit: an `fj pr create` that targets a repository other than `origin` (`--repo`, or a `cd` elsewhere in the same command) records a wrong URL. The command line is not parsed for it, because the skill passes shell variables there.

## Closing Question Guard

[closing-question-guard](hooks/src/bin/closing-question-guard.rs) is a Stop hook that blocks a turn whose final text ends with a plain-text question and that made no AskUserQuestion call, because such a turn leaves the session waiting for a typed reply and herdr sessions piled up idle. The rule alone already existed in the ask-me-to-do skill and was not followed.

- Precision over recall: a 2026-11 regex Stop hook for "not verified" phrases was dropped because about 30% of its hits were false positives. So only the last line of the last paragraph is read, code blocks, inline code, quoted strings, URLs, headings, quotes and table rows are ignored, and the line must end like a question to the user (Japanese `〜か？` forms, English questions starting with words such as Should, Do, Want). Replayed over the 934 turns of the 300 most recent transcripts on 2027-01-02, it flagged 48, all genuine closing questions.
- `stop_hook_active` lets the second stop through, so a session where AskUserQuestion is unavailable ends after one reminder instead of looping.
- Limit: only Claude Code runs it; pi, opencode and Antigravity rely on the rule text.

## Hooks as Rust Binaries

The guards run on every matching tool call, about six per Bash call, and interpreter start alone was about 12.6 ms of the 16 to 22 ms each Python hook took.
They are Rust binaries built from one crate in [hooks](hooks/Cargo.toml).

- One crate with one binary per hook: the hooks share the shell lexer, the path helpers and the decision output, while a binary per hook keeps each hook command a plain path and lets [agent-pre-tool-use](hooks/src/bin/agent-pre-tool-use.rs) run the guards as separate processes, so a crashing guard is still reported as that guard's failure.
  Rejected: a crate per hook, which duplicates the lexer or adds a shared crate anyway; one multi-call binary, which needs a subcommand in every hook command.
- The Python-compatible modules ([shlex](hooks/src/shlex.rs), [path](hooks/src/path.rs), [json](hooks/src/json.rs), [text](hooks/src/text.rs)) exist so decisions and messages stay byte-identical to the Python hooks the `*.test.sh` suites were written against.
  Only the text of errors Python raised differs: the exception type name is kept, the message is Rust's.
- [settings.json](settings.json) names each hook as `@claudeHooks@/bin/<name>`, which [home.nix](home.nix) replaces with the package's store path, so the settings file and the binaries are one closure: no `PATH` lookup, and no deploy in which the settings name a hook that is not there.
  agy, pi and opencode call `agent-pre-tool-use` from `PATH`, because their shims are tested as plain files; the binary arrives in the same home-manager generation as the shims.
- Trade-off: a Claude session started before the deploy keeps its old settings file, which runs `python3` on the removed `~/.claude/hooks/*.py`; `python3` exits 2 on a missing file, which Claude Code treats as a block, so such a session must be restarted.
- [herdr-agent-state](hooks/src/bin/herdr-agent-state.rs) ports herdr's integration script (version 11). `herdr integration install claude` would write the upstream script again, so a new integration version is ported by hand.

Compare the Rust binaries with the Python they replaced by running [the hot-path benchmark](../../tests/hot-path-bench/scripts/run.sh) with a ref that still has the Python files (for example `c4ef0d12`); it prints a hyperfine table.
