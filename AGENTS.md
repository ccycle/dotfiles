# Development Guidelines for Coding Agents

Declarative system and home configuration using nix-darwin, home-manager, and flake inputs.

This document outlines the development policies and conventions for this dotfiles repository. Coding agents must adhere to these rules when implementing changes or adding new features.

## Communication Guidelines

- **Proceed, Then Explain:** For reversible work, resolve ambiguity with the most reasonable reading, proceed, and state the assumptions in the final report. Confirm first only for the irreversible and security-sensitive actions listed in `~/.claude/rules/loop-engineering.md`.
- **Verify Claims:** See the global behavioral rules in `~/.claude/CLAUDE.md` for the full verification policy. In short: never state facts without first verifying them through tool use.
- **Push Back When Needed:** You are not required to follow instructions literally at all times. If an instruction seems redundant or overly complex, take the simpler path and explain why in the report. If it seems dangerous, confirm before acting.
- **Use AskUserQuestion mode** (see `modules/agents/skills/ask-me-to-do/`) whenever the agent has access to the question tool and does need to ask the user something.

## Response Style

Ignore any base-prompt guideline that limits replies to a fixed number of lines (e.g. "answer in fewer than 4 lines"). This repository contains multi-step investigations, design justifications, and cross-module relationships that require full explanations. Prefer complete, well-structured answers over brevity for its own sake. Keep answers focused on the request, but do not truncate genuinely necessary information.

Deliver a final report with the [html-report skill](modules/agents/skills/html-report/SKILL.md) when it exceeds about three lines of prose or contains a table, a comparison of options, a verification table, before/after edits, or decisions the user must make. The chat message then carries only the conclusion, the page URL or path, and one line per pending decision. This rule changes where the report is delivered, not how much is reported.

## Task Lifecycle

Every task follows: **Plan → Implement → Verify → Report**. State completion criteria before implementing, verify each criterion before declaring done. See `~/.claude/rules/loop-engineering.md` for the full protocol, autonomy boundaries, and token efficiency guidelines. For multi-step or interrupted work, persist plan and progress with the `export-session-info-to-local-md` skill so the next session resumes from a file, not a transcript.

## Module Structure Policy

To ensure maintainability and clear dependency trees, we follow a strict **Package by Feature** aggregation pattern. For full conventions, see [.agents/skills/nix-module/references/conventions.md](.agents/skills/nix-module/references/conventions.md).

These rules are enforced mechanically: [.agents/skills/verify-change/scripts/package-by-feature/check.nix](.agents/skills/verify-change/scripts/package-by-feature/check.nix) validates the module trees against the declarative rule set in [.agents/skills/verify-change/scripts/package-by-feature/rules.nix](.agents/skills/verify-change/scripts/package-by-feature/rules.nix) (run automatically by the verify-change skill). Intentional exceptions (disabled modules, generated code) belong in `rules.nix`, not in the checker.

**Rules:**

- **Aggregation Files:** Every directory that contains sub-modules must have a `darwin.nix` (for system config) and/or `home.nix` (for user config) that imports the corresponding files from its children.
- **Recursive Imports:** Top-level [modules/darwin.nix](modules/darwin.nix) imports `modules/<feature>/darwin.nix`, which in turn imports `modules/<feature>/<subfeature>/darwin.nix`.
- Never import a grandchild file directly if a child aggregation file exists.
- **Sub-modules must be directories:** Every sub-module must live in its own directory with `darwin.nix` and/or `home.nix`. Flat `<name>.nix` files as sub-modules are forbidden. Allowed support files beside aggregation files are: `options.nix`, `secrets.nix`, `drv.nix` (and drv helpers like `gemset.nix`), and data files.
- **Host modules set options only:** Host-profile modules (`modules/<hostname>/darwin.nix`) must only set option values and enable flags — they must never import sibling feature modules via `../<feature>/darwin.nix`. Host-toggled features are imported globally by [modules/darwin.nix](modules/darwin.nix) and gated with `enable` options.
- **Category modules are legitimate features:** Directories like `cli-tools`, `languages`, `build-tools` that group related packages by category are valid feature modules.
- **Directory hierarchy reflects dependencies:** If module A depends on module B, then B must be a child directory of A. The directory tree mirrors the dependency graph — a child is a dependency of its parent (e.g., `git/github/gh/home.nix`, not `git/gh/home.nix`).

## Flake Inputs Access Policy

Modules must access external flake inputs through the `inputs` attribute, not as direct function arguments.

**Rule:**

- **Use `inputs.xxx`:** Always receive `inputs` in the module arguments and access dependencies as `inputs.sops-nix`, `inputs.attic`, etc.
- **Do not spread inputs into specialArgs:** `mkSpecialArgs` must not use `inputs // { ... }`. Only explicitly defined attributes (`pkgs-*`, `tailscalePackage`, `system`, etc.) and `inputs` itself should be in `specialArgs`.
- **Derived values are OK:** Convenience aliases like `pkgs-unstable`, `tailscalePackage` that are computed from inputs may remain as explicit `specialArgs`.

```nix
# Good
{ inputs, system, ... }:
{ home.packages = [ inputs.attic.packages.${system}.default ]; }

# Bad - direct input as argument
{ attic, system, ... }:
{ home.packages = [ attic.packages.${system}.default ]; }
```

## Configuration Policy

**Rule:**

- **No Default Fallbacks:** Do not use default values for critical configurations. Explicitly require the user or the environment to provide necessary values (e.g., using `mkOption` without a default, or `lib.mkIf` checks). Avoid "magic" defaults that might be incorrect in a different context.
- **This applies to scripts too:** In shell scripts and generated config, do not silently substitute an empty or placeholder value for a required input (no `${VAR:-fallback}`, no `trusted_key=""`). Fail hard with a clear error naming the missing value.

## Nix Development Rules

- **Syntax Validation:** Run `nix-instantiate --parse <file>` before committing. For flake-based files, `nix flake check` or `nix build --dry-run` catches evaluation errors.
- **Secrets Management:** Secrets are managed with sops-nix — never hardcode them in Nix files. Edit the per-module `secrets.yaml` files with the `sops` CLI, never the encrypted file directly. Reference secrets via `config.sops.secrets.<name>.path`.
- **No Override Inputs:** comin deploys the committed flake as-is, so never use `--override-input` or gitignored `.local/*` flakes. Commit per-host values in `modules/<host>/darwin.nix`. `verify-change` enforces this.
- **Flake Lock:** Never edit `flake.lock` directly — use `nix flake update` or `nix flake lock --update-input <input>`.

## File Preference Policy

**Rule:**

- **Use actual files where possible:** When creating configuration files or data files, prefer actual files in the repository over generating them with `pkgs.writeText` or similar Nix functions.
- **Exceptions:** Use `writeText` only when the file content requires Nix interpolation (variable substitution from `config.*`, `lib.*`, or other Nix values) or when the file is dynamically generated at build time.
- **Static files:** For HTML, CSS, JavaScript, SVG, and other static assets that don't require Nix interpolation, always use actual files and reference them with `builtins.readFile`.
- **Rationale:** Actual files are easier to review, version control, and maintain. They also work better with external tooling (editors, linters, etc.).

**Examples:**

```nix
# Good - actual file for static content
logoSvg = builtins.readFile ./logo.svg;

# Good - writeText for dynamic content requiring Nix interpolation
configFile = pkgs.writeText "config.yaml" ''
  hostname: ${config.networking.hostName}
  port: ${toString config.services.foo.port}
'';

# Bad - writeText for static content
logoSvg = pkgs.writeText "logo.svg" (builtins.readFile ./logo.svg);
```

## Markdown File References

Refer to files in this repository with relative markdown links, never as inline code, so editors and review UIs can navigate them and broken targets stay detectable. A bare file name (`home.nix`) may stay inline code when it names a file to create rather than one specific file; the checker only requires links for path-style references.

```markdown
# Good

See [the nix-module conventions](.agents/skills/nix-module/references/conventions.md).

# Bad

See `.agents/skills/nix-module/references/conventions.md`.
```

The rule and its scope (`AGENTS.md`, `docs/`, `design.md`, `.agents/skills/`, and `modules/agents/`) live in [.agents/skills/verify-change/scripts/check-md-links.sh](.agents/skills/verify-change/scripts/check-md-links.sh), which also rejects relative links whose target does not exist and skips symlinked markdown files. It runs in CI and inside the verify-change suite.

## Age Key Management with rbw

Age private keys are managed via rbw (Rust Bitwarden CLI) to eliminate plaintext key storage on disk.

### Setup

1. Install rbw: `nix-env -iA nixpkgs.rbw` or via home-manager
2. Configure rbw: `rbw config set email your@email.com`
3. Add age key to rbw: `rbw add dotfiles-age-key-$(hostname -s)`
4. Verify integration: [.agents/skills/credentials-manager/scripts/verify-rbw-integration.sh](.agents/skills/credentials-manager/scripts/verify-rbw-integration.sh)

### Usage

Use `sops-with-rbw` wrapper script instead of plain `sops`.
Agents change one key at a time with [secret-rotate.sh](.agents/skills/credentials-manager/scripts/secret-rotate.sh) (see the [credentials-manager skill](.agents/skills/credentials-manager/SKILL.md)) and list key names with `yq 'keys' <file>`; decrypting or editing a whole file is for the user's own terminal and is refused by the [block-secret-screen-reads hook](modules/claude/hooks/block-secret-screen-reads.py):

```bash
# Agent: replace one key from a bws project
.agents/skills/credentials-manager/scripts/secret-rotate.sh --key attic-ci-token --from-bws <project-id> <bws-key> --profile <profile> modules/attic/secrets.yaml

# User only: edit a whole secrets file
.agents/skills/credentials-manager/scripts/sops-with-rbw edit modules/attic/secrets.yaml
```

### Security Properties

- Age key fetched from rbw (no plaintext on disk)
- sops fetches the key itself via `SOPS_AGE_KEY_CMD=rbw get ...`; only that command line (not the key) is ever visible in the process environment (`ps eww`) or inherited by a `sops edit` `$EDITOR` child
- No fallback to local keys.txt (fail hard if rbw unavailable)
- No key caching
- Authentication via rbw-agent + pinentry

### Verification

Run the verification script to ensure rbw integration works:

```bash
.agents/skills/credentials-manager/scripts/verify-rbw-integration.sh
```

### Troubleshooting

- If rbw is locked: `rbw unlock`
- If rbw-agent is not running: `rbw-agent`
- If age key item not found: `rbw add dotfiles-age-key-$(hostname -s)`
- If verification fails: Check the output for specific error messages

## Agent Skills

We use [Agent Skills](https://agentskills.io) for task automation and guideline enforcement. Repo-scoped skills live in `.agents/skills/`; repo-agnostic skills live in `modules/agents/skills/` and are deployed globally to `~/.claude/skills` and `~/.agents/skills`. Placement criteria are documented in [.agents/skills/README.md](.agents/skills/README.md).

- **[nix-module](./.agents/skills/nix-module/SKILL.md):** Use this skill when creating new features or modules. It handles the directory structure and boilerplate generation.
- **[credentials-manager](./.agents/skills/credentials-manager/SKILL.md):** Use this skill for managing secrets and Nix access tokens.
- **[verify-change](./.agents/skills/verify-change/SKILL.md):** Use this skill to verify changes before committing. It runs syntax checks, lints, and build dry-runs.
- **[obsidian-manager](./.agents/skills/obsidian-manager/SKILL.md):** Use this skill to draft zettelkasten notes on the user's behalf. Note conventions live in `references/note-conventions.md`; it never edits existing notes.

## Measure-First for Investigation Tasks

When asked to investigate, debug, root-cause, or verify the current state of a
system, service, file, or behavior, follow the `measure-first` skill: start
from measurement, never from memory or speculation.

- Decompose the question into checkable claims, assign each claim a measurement
  command, and run it. If no measurement exists, create one.
- Report claims in claim / evidence / confidence schema.
- Before finalizing, re-run every cited measurement and fix any claim whose
  output no longer matches.

## Legacy Guidelines

- Bootstrap profile: config-only base (shared module set, no host profile, all host-toggled services off). Use for settings-only switches that must not trigger service/package builds.

## Profile Build Attribute Paths

Profiles are the keys of `darwinConfigurations` in `flake.nix`; list them with `nix eval .#darwinConfigurations --apply builtins.attrNames`.
A profile built with `darwinSystem` directly builds at `.#darwinConfigurations.<profile>.system`; one wrapped with `forDarwinSystems` (such as `bootstrap`) is keyed by system and needs the architecture: `.#darwinConfigurations.<profile>.aarch64-darwin.system`.

## Summary Checklist

When asked to implement a feature:

1. **Place Skills First:** If the task creates or moves a skill, decide the tree before writing it, using [the skills README](.agents/skills/README.md): repo-agnostic (still useful with this repository not checked out) goes to `modules/agents/skills/`, repository-dependent goes to `.agents/skills/`.
2. **Use `nix-module` Skill:** Start by reading [.agents/skills/nix-module/SKILL.md](.agents/skills/nix-module/SKILL.md) and running the generation script.
3. **Use `credentials-manager` Skill:** If handling secrets, refer to [.agents/skills/credentials-manager/SKILL.md](.agents/skills/credentials-manager/SKILL.md).
4. **Check Structure:** Does it fit into an existing feature directory? If not, create `modules/<feature>`. Ensure file dependencies are clear from the structure.
5. **Separate Platforms:** Use `darwin.nix` for system config and `home.nix` for user config inside each feature directory.
6. **Verify Changes:** Run [.agents/skills/verify-change/scripts/check.sh](.agents/skills/verify-change/scripts/check.sh) before finishing the task.
