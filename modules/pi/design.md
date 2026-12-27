# pi Design

## Purpose

Install the `pi` coding-agent CLI as a hermetic, Cachix-cacheable Nix package, symlink the shared AI-behavioral rules from `modules/agents/rules` into its config directory — the same live-editable symlink pattern used for Claude and Cursor — and declaratively point pi at the self-hosted local inference server (`modules/llm-server`) via `~/.pi/agent/models.json`.

## Non-Goals

- Building `pi` ourselves via `buildNpmPackage`/`importNpmLock` (the pattern used for `@opencode/cli` in `modules/nodejs/node-tools`). Blocked by the npm behavior described below; delegated entirely to the upstream `pi.nix` flake instead.
- Using `pi.nix`'s `programs.pi.coding-agent` home-manager module. Only its `packages.<system>.coding-agent` output is consumed (exposed here as the `piPackage` special arg, alongside `herdrPackage`/`hunkPackage`). The module wraps the binary in a generated shell script that injects `rules`/`settings`/`environment` at runtime instead of writing real files, which doesn't fit this repo's convention of symlinking config files directly into the dotfiles checkout. `jail.enable` (bubblewrap sandboxing) is also part of that module and is Linux-only besides, moot for this Darwin-only repo.
- Nix-store (`.text`-owned) management of `~/.pi/agent/settings.json`. That file mixes interactive state pi persists at runtime (`lastChangelogVersion`, `/model`, `pi install` packages, etc.), so it is merged into a regular file at activation time instead of owned read-only in the Nix store. See "settings.json — Activation Merge" below.

## Why This Structure

`pi`'s dependency tree pulls in a package, nested several levels deep through one of its AI-provider integrations, that npm cannot install strictly from a lockfile: npm re-derives that package's requirements from the _actual_ manifest embedded in its dependent's published tarball rather than trusting the lockfile, then falls back to a live registry fetch to reconcile the two. This reproduces with a plain `npm install` or `npm ci --offline`, independent of Nix, and survives editing the lockfile to remove the offending dependency entirely — so no lockfile-level fix is available. It specifically breaks `pkgs.importNpmLock.buildNodeModules` (the mechanism [modules/nodejs/node-tools/drv.nix](../nodejs/node-tools/drv.nix) uses), because that mechanism reconstructs `node_modules` fully offline inside the build sandbox.

`github:lukasl-dev/pi.nix` avoids this by using plain `buildNpmPackage` with a precomputed `npmDepsHash` instead: the dependency-fetch step runs as a fixed-output derivation, which is allowed network access and is instead verified after the fact by content hash. That sidesteps the specific offline-reconstruction failure entirely. The flake also carries the source patches upstream `pi` needs to build outside its own monorepo tooling (workspace build-order fixes, vendored `models.generated.ts`/provider files, changelog URL rewrites) and stays current: `VERSION.json` is bumped by an automated daily cron job in that repo, tracking upstream `pi` releases within about a day. The exact pinned version lives in that `VERSION.json` (do not hardcode a pi version here); pull it forward in lockstep with upstream by running `nix flake update pi`.

The `~/.pi/agent/AGENTS.md` symlink (in [modules/agents/rules/home.nix](../agents/rules/home.nix)) relies on a real `pi` feature, not something `pi.nix` adds: `pi` reads that path as its global instruction file the same way it reads a project-level `AGENTS.md`/`CLAUDE.md`.

## models.json — Pointing pi at the Local Server

`~/.pi/agent/models.json` declares a single custom provider (`ollama`, id and URL from [modules/llm-server/catalog.json](../llm-server/catalog.json), the same single source of truth [modules/opencode/home.nix](../opencode/home.nix) consumes) with the catalog's model list. This is the one declarative pi config file that is safe to own: unlike `settings.json` it holds no interactive state.

The provider is a custom `openai-completions` entry (pi has no built-in Ollama provider). An explicit OpenAI-compatible provider with a fixed model list is the deterministic path, and mirrors how opencode already calls the same server.

`apiKey: "none"` is a dummy: Ollama does not authenticate, but pi treats models as available only when the provider has an API key configured.

Models flagged `"thinking": true` in the catalog get `reasoning: true`, and pi drives thinking with its default `reasoning_effort` format, which Ollama honors (`none` disables thinking). Under the previous llama-swap backend this needed per-model `chat_template_kwargs`; Ollama applies the chat template itself, so no per-model template knobs remain. Without the flag (Gemma models), no reasoning is enabled and the request is a plain system-role chat call.

Verified end-to-end against the live Ollama server through the Caddy vhost: `pi --list-models` shows all catalog models with thinking correctly flagged, the model ID's colon (`ollama/ornith-1.5:35b-mlx`) parses correctly, and `pi -p` returns output from both the default model and `ollama/qwen3.6:35b-mlx --thinking high`.

## DeepSeek via the Native `opencode` Provider

To use opencode zen's free DeepSeek models (e.g. `opencode/deepseek-v4-flash-free`) as pi's default model **with working tool calls**, the baseline points `defaultProvider` at pi's **built-in `opencode` provider** rather than at the `opencode-cli` bridge.

Why not the `opencode-cli` bridge (`opencode-pi` extension): that extension registers an `opencode-cli` provider that shells out to `opencode run`, denies opencode's native tools (bash/read/edit/...), and asks the model to emit `<pi_tool_call>{...}</pi_tool_call>` text markers which it reparses into pi tool calls. DeepSeek free models do not emit those markers — they emit opencode's native `tool_use` events (verified: `opencode run -m opencode/deepseek-v4-flash-free` produces `{"type":"tool_use","part":{"tool":"bash",...}}`). The bridge treats that as a hard error (`OpenCode attempted to use its disabled native tool (bash)`, `opencode-pi/src/index.ts`), so every real tool call fails. The bridge is inherently model-fragile: it only works for models that cooperate with the text-marker convention.

pi's built-in `opencode` provider instead talks the zen wire protocol directly at `https://opencode.ai/zen/v1` (`@earendil-works/pi-ai/dist/providers/data/opencode.json`, which lists `deepseek-v4-flash-free` with `api: "openai-completions"`, `reasoning: true`, zero cost) and runs through pi's native OpenAI-compatible tool-call pipeline — real `tool_calls`, no text markers. `pi-free` already wires this provider up via its built-in toggle (free mode), so no extra package is needed.

Constraint: unlike the `opencode run` CLI (which serves the free models with no account), the native `opencode` provider requires a **valid zen API key** — pi refuses a missing key (`No API key found for opencode`) and the gateway rejects a dummy one (`401: Invalid API key.`). The key must be provisioned via `/login opencode` (stored in `~/.pi/agent/auth.json`, a secret not managed by this repo) or the `OPENCODE_API_KEY` env var.

## settings.json — Activation Merge

`~/.pi/agent/settings.json` mixes declarative preferences (`theme`, `defaultThinkingLevel`, `enableSkillCommands`, baseline `packages`) with interactive state `pi` persists at runtime (`lastChangelogVersion`, `/model`, `pi install`). Unlike Claude Code (see [modules/claude/design.md](../claude/design.md)), `pi` 0.85.1 has no `--settings` flag or settings layer that would keep tracked defaults outside the file `pi` writes (`PI_CODING_AGENT_DIR` moves the entire `~/.pi/agent` directory, including `auth.json` and `sessions/`).

The tracked [settings.json](settings.json) is therefore merged into the live `~/.pi/agent/settings.json` at activation time by [merge-settings.sh](merge-settings.sh) (matching [modules/antigravity-cli/design.md](../antigravity-cli/design.md)): declared keys win, runtime-only keys (such as `lastChangelogVersion`) survive, `packages` is the union of both, and any legacy symlink is atomically replaced by a regular 0600 file without modifying its target.

Consequences:

- Runtime writes from `pi` (`/model`, `pi config`, `pi install`, changelog version bumps) land only in `~/.pi/agent/settings.json` and never dirty the tracked dotfiles checkout or block `comin` deploys.
- To make a preference or package change permanent across machines, edit [settings.json](settings.json) and commit it.
- Removing a package from [settings.json](settings.json) requires `pi remove` on existing hosts because `packages` is unioned with live state.

## Herdr Guards Extension

[herdr-guards.ts](herdr-guards.ts) is a global extension that hands every `tool_call` to the shared herdr guard adapter (see [herdr](../herdr/design.md#top-workspace)) and blocks the call on a deny. It sits beside herdr's own extension as a separate file because `herdr integration install pi` overwrites only its own file and leaves siblings alone (measured against herdr 0.9.5). No other writer touches it, so it is linked, not merged.

It fails closed: when the adapter is missing, exits non-zero, times out or prints something unparsable, the call is blocked. pi itself blocks a call whose `tool_call` handler throws.

Only the built-in `bash`, `write` and `edit` tools are inspected; tools that pi packages or other extensions register pass unchecked.

Rejected: filtering tool names in the extension before spawning the adapter. It would be a second copy of the adapter's tool table, and a tool missing from one copy would bypass the guard silently.

## Rejected Alternatives

- **Out-of-store symlink for `~/.pi/agent/settings.json`** (the previous design): `pi` writes through the symlink at runtime (`lastChangelogVersion`, `/model`, `pi install`), which dirties the main dotfiles checkout and blocks fast-forwards and `comin` deploys — the same failure mode rejected in [modules/claude/design.md](../claude/design.md).
- **`buildNpmPackage`/`importNpmLock` via `modules/nodejs/node-tools`**: blocked by the npm behavior described above.
- **`pnpm add --global` from a `home.activation` step** (mirroring `modules/herdr`'s imperative-installer pattern): worked and was implemented first, but was abandoned once `pi.nix` was found. It traded away Nix's hermeticity and Cachix caching, required network access on every `darwin-rebuild switch`, and needed an explicit `--ignore-scripts` decision to avoid running arbitrary install scripts with full user permissions outside any sandbox.
- **`node2nix`**: forbidden repository-wide — removed from nixpkgs and unmaintained.
- **`programs.pi.coding-agent.rules`**: works (verified: builds and injects the intended content via `--append-system-prompt`), but was rejected in favor of the plain `home.packages` + symlink approach above, to keep `pi` consistent with how every other agent's rules file is managed in this repo.
- **`opencode-cli` bridge** (`opencode-pi` extension): shells out to `opencode run` and bridges pi tool calls via `<pi_tool_call>` text markers. Reachable its without any account (reusing the local opencode CLI's anonymous access to free models), but the text-marker convention is model-fragile — DeepSeek free models emit native opencode `tool_use` events instead, which the bridge hard-errors on, so tool calls failed. Superseded by the native `opencode` provider once a zen API key is available; see "DeepSeek via the Native `opencode` Provider".

## Constraints

- `pi.nix` pins its own `nixpkgs` (`nixos-unstable`) rather than following this repo's `nixpkgs` input, since its build carries upstream-specific patches tested against that pin. Left un-followed deliberately — forcing `.follows` risks breaking a build that was never tested against this repo's `nixpkgs-26.05`.
- Freshness tracks `pi.nix`'s own sync cadence (daily cron in that repo) plus whenever this repo runs `nix flake update` on the `pi` input — not continuous per-build "latest" like an imperative installer would give.
- `~/.pi/agent/AGENTS.md` only gets `rules.md`, not the topic-specific `rules/loop-engineering.md` — a real file can only symlink to one source, and `pi` has no directory-of-files convention like Claude's `~/.claude/rules/` to point at instead. This matches how Cursor is already handled in the same file.
- models.json's `baseUrl` is the tailnet hostname `http://llm.mac-mini-m4-pro.internal/v1`, so pi only talks to the local server when the tailnet DNS is reachable and `services.llm-server` is up (mac-mini-m4-pro). The file is generated on every host regardless of that enablement, same as the opencode config.
- The saved default in [settings.json](settings.json) is merged into `~/.pi/agent/settings.json` at activation time (see "settings.json — Activation Merge"). Runtime writes stay in `~/.pi/agent/settings.json` without dirtying the repo; declared keys re-apply on the next `darwin-rebuild`.
