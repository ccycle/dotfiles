# Declarative rules for the Package by Feature structure validator.
# Consumed by check.nix. Canonical prose spec:
# .agents/skills/nix-module/references/conventions.md
{
  # Module trees to validate, relative to the repo root.
  roots = [
    "modules"
  ];

  # Aggregation file names. A directory is a feature module iff it
  # contains at least one of these.
  aggregationFiles = [
    "home.nix"
    "darwin.nix"
  ];

  # Non-aggregation .nix files allowed inside the module trees.
  supportFiles = [
    "options.nix"
    "secrets.nix"
    "drv.nix"
    "gemset.nix"
    "age-keys.nix" # age key ledger: hosts / transitionKeys / per-file recipient rules for sops
    "config.nix" # build-time config derivation helper (e.g. caddy config.nix)
  ];

  # Directory names never descended into: untracked runtime output of
  # co-located tests (npm deps, container data that may be unreadable to the
  # user, Playwright reports). Walking them is slow and can abort the eval.
  skipDirNames = [
    "node_modules"
    ".state"
    "test-results"
  ];

  # Paths (repo-relative) fully exempt from every check.
  exemptPaths = [ ];

  # Feature directories intentionally not imported by their parent
  # aggregator (e.g. temporarily disabled via a commented-out import).
  allowUnimported = [ ];

  # Repo-root directories that ../ references may escape into
  # (conventions.md §3 allows shared helpers under utils/).
  crossHierarchyAllowed = [
    "utils"
  ];

  # Module-internal paths that other features consume via ../ even though
  # they are not children (conventions.md §3 dependency rule exceptions).
  # The owner keeps the file; listing it here makes the coupling explicit,
  # and test selection treats a change under it as affecting every feature.
  sharedPaths = [
    "modules/agents/credentials/id_ed25519_agent.pub" # agent signing key trusted by comin and git
    ".agents/skills/dora-metrics/scripts/measure.py" # DORA measurement script run hourly by the monitoring dora-metrics collector
    "modules/git/user/id_ed25519_signing.pub" # SSH signing key read by comin for commit verification
    "modules/herdr/pr-state" # crate with the PR lookups of herdr-attachments and herdr-graphs
    "modules/herdr/attachments/config.toml" # herdr-graphs tests that its [forges] table matches
    "modules/monitoring/ca" # peers' public Caddy root certificates, trusted by the restic-backup sender
    "modules/llm-server/catalog.json" # model catalog read by opencode and pi
    "modules/nodejs/node-tools" # npm lockfile reused by pi-web
    "modules/pocket-id/tests/lib" # passkey login helper imported by every pocket-id-fronted e2e suite
    "modules/static-reports/tests/lib" # e2e report publish and prune helper sourced by every e2e suite
  ];

  # Host profile modules: imported directly by flake.nix, so their parent
  # aggregator does not import them, and they may only set option values —
  # never import sibling features.
  hostModules = [
    "modules/mac-mini-m4"
    "modules/mac-mini-m4-pro"
    "modules/macbook-air-m1"
  ];
}
