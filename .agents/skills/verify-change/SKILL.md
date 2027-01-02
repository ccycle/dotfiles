---
name: verify-change
description: Verify changes to this repo with syntax, structure and lint checks. Run check.sh --no-build once before pushing, not after each edit (right after editing a .nix file, only nix-instantiate --parse that file). CI builds the profiles.
---

# Change Verification

This skill provides a comprehensive check suite to ensure that your changes to the dotfiles do not break the system.

## Usage

Run the verification script from the repository root:

```bash
.agents/skills/verify-change/scripts/check.sh [--script-tests|--skip-script-tests] [--no-build | profile]
```

Profiles are discovered from the flake's `darwinConfigurations`. If no profile is specified, all profiles compatible with the current system (architecture) are checked.

Pass `--no-build` by default: it runs every check except the profile builds (steps 3 and 4), which [verify.yaml](../../../.forgejo/workflows/verify.yaml) runs on push. The builds take minutes locally and duplicate that CI job.

## Checks Performed

1.  **Syntax Check:** Parses all `.nix` files using `nix-instantiate --parse` to catch syntax errors immediately.
2.  **Structure Check:** Validates the Package by Feature layout of `modules/` (aggregation imports, support-file whitelist, no cross-hierarchy imports, host modules set options only). Rules are declared in [scripts/package-by-feature/rules.nix](scripts/package-by-feature/rules.nix) and evaluated by [scripts/package-by-feature/check.nix](scripts/package-by-feature/check.nix); to allow an intentional exception, edit `rules.nix` (e.g. `allowUnimported`, `exemptPaths`).
3.  **Build:** Builds the darwin configuration for the specified (or all) profiles in parallel without switching, ensuring that all dependencies and modules can be resolved.
    Each profile builds `.#darwinConfigurations.<profile>.system`, or `.#darwinConfigurations.<profile>.<system>.system` for a profile keyed by system (such as `bootstrap`); profiles for another architecture are skipped.
4.  **Expected Binaries:** If any module declares an `expected-bins.txt` (one binary name per line, colocated with the module that adds the package - see `modules/cli-tools/expected-bins.txt` for a reference example), checks that profile's built closure (both `environment.systemPackages`'s `sw/bin` and each home-manager user's `home.path/bin` - a package attribute name doesn't always match its binary name, e.g. `ripgrep` -> `rg`) and confirms every declared binary is actually present. Skipped entirely when no module declares one.
5.  **Markdown References:** Checks that markdown prose refers to repository paths as relative links rather than inline code, and that every relative link target exists.
6.  **herdr Config:** Runs `herdr config check` (herdr taken from the flake input, so it works on the CI runner) against a temp copy of [modules/herdr/config.toml](../../../modules/herdr/config.toml); the live config symlinks into the main checkout, so without this a worktree typo is only found after merge.
7.  **Unreferenced Scripts:** Fails on a script under a skill's `scripts/` that nothing calls, naming the script; delete it or add the caller. See [check-unreferenced-scripts.sh](scripts/check-unreferenced-scripts.sh).
8.  **Script Tests:** Runs all tracked `*.test.sh` tests in parallel (excluding [bws-agent.test.sh](../../../modules/agents/skills/bws/scripts/bws-agent.test.sh)) whenever local changes match the [script-tests.yaml](../../../.forgejo/workflows/script-tests.yaml) gate. Pass `--script-tests` to force-run or `--skip-script-tests` to skip; skipped automatically in CI because the workflow runs them in a dedicated job.
9.  **Shortcut Tapes:** Runs the tapes of the [cli-shortcut-snapshot skill](../cli-shortcut-snapshot/SKILL.md) in `--check` mode, so a change cannot silently break a tape. Local changes to modules/herdr run every tape but the `secret-*` ones, changes to the [credentials-manager scripts](../credentials-manager/scripts) run the `secret-*` ones, and changes to the tape suite run all of them. Runs after every other check and build, so a tape failure does not hide their results. Skipped in CI: no workflow runs the tapes, so run them locally before pushing.
10. **Untracked Files:** Fails on any untracked, non-ignored file, naming each one; a flake build reads only git-tracked files, so such a file was not part of what the build checked. Fix with `git add -N <file>` (intent-to-add) or ignore the file. See [check-untracked-files.sh](scripts/check-untracked-files.sh).
11. **Tracing Capture:** Fails on a Rust file under `modules/` that installs a thread-local `tracing` subscriber (`tracing::subscriber::set_default`, `with_default`, or `.set_default()`), naming the file and line. A test that captures log output that way passed locally but captured nothing in the Nix `checkPhase`; inject the log sink into the code under test instead. See [check-tracing-capture.sh](scripts/check-tracing-capture.sh).
12. **Grafana Dashboards:** Parses every [dashboard JSON](../../../modules/monitoring/grafana/dashboards) and fails on a duplicate dashboard `uid` across files, a duplicate or missing panel `id` (panels inside collapsed rows included), an empty panel `title` or `type`, a `{{peer}}` legend on a `peer=~"$peer"` query (this host's own series have no `peer` label), or a `histogram_quantile` whose buckets are not aggregated `by (le)`. See [check-grafana-dashboards.py](scripts/check-grafana-dashboards.py).
13. **Skill Frontmatter:** Parses the frontmatter of every tracked `SKILL.md` with yq and fails, naming the file and the fix, when it is missing, is not a valid YAML mapping, or has a `description` over 1024 characters. Claude Code tolerates an unquoted value containing `: `, but pi does not and drops the skill. CI also runs it from [lint.yaml](../../../.forgejo/workflows/lint.yaml) on every push, because verify.yaml skips skill-only changes. See [check-skill-frontmatter.sh](scripts/check-skill-frontmatter.sh).
14. **macOS Defaults Drift:** On the profile named after the current host, outside CI, prints each declared macOS setting whose live value differs, without failing. See [the macOS settings design](../../../modules/system/design.md).
15. **Agent Hook Parity:** Fails when a hook script wired in [modules/claude/settings.json](../../../modules/claude/settings.json) is neither run by the shared adapter [agent-pre-tool-use](../../../modules/claude/hooks/src/bin/agent-pre-tool-use.rs) (nor wired in every other agent's hook file) nor listed with a reason in the script's `CLAUDE_ONLY`, and when a `CLAUDE_ONLY` entry is stale. See [check-agent-hook-parity.py](scripts/check-agent-hook-parity.py).

## Affected Test Suites

Test suites co-located with their feature (`modules/<feature>/tests/<name>/`) are not part of `check.sh`, since most need Docker and minutes per run; a suite that needs neither opts in with a `run.test.sh` beside its `run.sh`. List the ones the current change affects, or run them with `--run`:

```bash
.agents/skills/verify-change/scripts/select-tests.sh [--run] [base-ref]
```

The selection rule is documented in [select-tests.sh](scripts/select-tests.sh) itself.

## When to Use

- Once, before pushing a branch, with `--no-build`.
- Not after each edit: right after editing a `.nix` file, run only `nix-instantiate --parse <file>` on it.
- Without `--no-build` only when you need the system output or are debugging a "why my config isn't building" issue or a CI build failure.
