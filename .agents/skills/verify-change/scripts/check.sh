#!/usr/bin/env bash
set -e

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)"
cd "${REPO_ROOT}"

# --- Configuration & Helpers ---
SYSTEM=$(nix eval --raw --impure --expr 'builtins.currentSystem')
echo "Detected system: $SYSTEM"

function check_syntax() {
  echo "=== 🔍 Checking Nix Syntax ==="
  find . -name "*.nix" -not -path "*/node_modules/*" -not -path "*/.git/*" -print0 | xargs -0 nix-instantiate --parse >/dev/null
  echo "✅ Syntax check passed."
}

function check_structure() {
  echo "=== 📦 Checking Package by Feature structure ==="
  local report
  report=$(nix eval --json --impure \
    --expr 'import ./.agents/skills/verify-change/scripts/package-by-feature/check.nix { repoRoot = ./.; }')
  if [ "$(echo "$report" | jq -r '.ok')" != "true" ]; then
    echo "$report" | jq -r '.violations[] | "❌ [\(.rule)] \(.file): \(.message)"'
    echo "Structure check failed ($(echo "$report" | jq -r '.count') violation(s))."
    echo "Rules are declared in .agents/skills/verify-change/scripts/package-by-feature/rules.nix."
    return 1
  fi
  echo "✅ Structure check passed."
}

function check_md_links() {
  echo "=== 🔗 Checking markdown file references ==="
  "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-md-links.sh"
  echo ""
}

function check_untracked_files() {
  echo "=== 👻 Checking for untracked files the flake build would skip ==="
  "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-untracked-files.sh"
  echo ""
}

function check_tracing_capture() {
  echo "=== 🔇 Checking Rust tests for thread-local tracing capture ==="
  "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-tracing-capture.sh"
  echo ""
}

function check_skill_frontmatter() {
  echo "=== 🧾 Checking SKILL.md frontmatter parses as strict YAML ==="
  "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-skill-frontmatter.sh"
  echo ""
}

function check_grafana_dashboards() {
  echo "=== 📊 Checking Grafana dashboard JSON ==="
  python3 "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-grafana-dashboards.py" "${REPO_ROOT}/modules/monitoring/grafana/dashboards"
  echo ""
}

function check_unreferenced_scripts() {
  echo "=== 🧹 Checking skill scripts for callers ==="
  "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-unreferenced-scripts.sh"
  echo ""
}

function check_prometheus_rules() {
  echo "=== 🚨 Running Prometheus rule tests ==="
  "${REPO_ROOT}/modules/monitoring/tests/rules/scripts/run.sh"
  echo ""
}

# comin evaluates the committed flake purely, so anything injected with
# --override-input (e.g. gitignored .local/* flakes) silently diverges from
# what comin deploys. All per-host values must be committed in
# modules/<host>/darwin.nix instead. See modules/comin/design.md.
function check_no_override_input() {
  echo "=== 🚫 Checking for --override-input usage ==="
  local hits
  hits="$(git -C "${REPO_ROOT}" grep --untracked -nE -- '--override-input|"path:' -- ':!*.md' ':!flake.lock' ':!.agents/skills/verify-change/scripts/check.sh' || true)"
  if [ -n "${hits}" ]; then
    echo "${hits}"
    echo "❌ --override-input / path: flake inputs are forbidden; commit the value in modules/<host>/darwin.nix." >&2
    return 1
  fi
  echo "✅ No --override-input usage."
  echo ""
}

function check_no_downstream_names() {
  echo "=== 🏷️ Checking for downstream consuming-flake names ==="
  local hits
  hits="$(git -C "${REPO_ROOT}" grep --untracked -nE -- 'dotfiles-work([^A-Za-z0-9_-]|$)' -- ':!.agents/skills/verify-change/scripts/check.sh' || true)"
  if [ -n "${hits}" ]; then
    echo "${hits}"
    echo '❌ Downstream flake names are forbidden in dotfiles; write "a consuming flake" instead.' >&2
    return 1
  fi
  echo "✅ No downstream flake names found."
  echo ""
}

function check_drv_call_sites() {
  echo "=== 📦 Checking drv.nix call sites ==="
  python3 "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-drv-call-sites.py" "${REPO_ROOT}"
  echo "✅ Every drv.nix has one call site."
  echo ""
}

function check_agent_hook_parity() {
  echo "=== 🤝 Checking Claude Code hooks reach every agent ==="
  python3 "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-agent-hook-parity.py" "${REPO_ROOT}"
  echo ""
}

function check_agent_config_parity() {
  echo "=== 🤝 Checking rules and skills reach every agent ==="
  python3 "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-agent-config-parity.py" "${REPO_ROOT}"
  echo ""
}

function check_herdr_config() {
  echo "=== 🖥️ Checking herdr config ==="
  "${REPO_ROOT}/.agents/skills/verify-change/scripts/check-herdr-config.sh" "${REPO_ROOT}/modules/herdr/config.toml"
  echo "✅ herdr config check passed."
  echo ""
}

function check_shortcut_tapes() {
  if [ -n "${GITHUB_ACTIONS:-}" ]; then
    echo "=== ⌨️ Skipping shortcut tapes in CI (local only: run check.sh or cli-shortcut-snapshot before pushing) ==="
    echo ""
    return 0
  fi
  local run_herdr=0 run_secret=0
  if has_changes_matching "${HERDR_TAPES_GATE_REGEX}"; then run_herdr=1; fi
  if has_changes_matching "${SECRET_TAPES_GATE_REGEX}"; then run_secret=1; fi
  if [ "${run_herdr}${run_secret}" = "00" ]; then
    echo "=== ⌨️ Skipping shortcut tapes (no change matches ${HERDR_TAPES_GATE_REGEX} or ${SECRET_TAPES_GATE_REGEX}) ==="
    echo ""
    return 0
  fi
  echo "=== ⌨️ Running shortcut tapes ==="
  local tape name failed_tapes=()
  for tape in "${REPO_ROOT}"/tests/cli-shortcut-snapshot/tapes/*.tape; do
    name="${tape#"${REPO_ROOT}/"}"
    case "${tape##*/}" in
    secret-*) [ "${run_secret}" -eq 1 ] || continue ;;
    *) [ "${run_herdr}" -eq 1 ] || continue ;;
    esac
    echo "--- ${name}"
    if ! "${REPO_ROOT}/.agents/skills/cli-shortcut-snapshot/scripts/run.sh" --check "${tape}"; then
      failed_tapes+=("${name}")
    fi
  done
  if [ "${#failed_tapes[@]}" -ne 0 ]; then
    printf '❌ shortcut tape failed: %s\n' "${failed_tapes[@]}" >&2
    return 1
  fi
  echo "✅ All shortcut tapes passed."
  echo ""
}

function check_formatting() {
  echo "=== 🎨 Checking formatting (same treefmt as the CI Formatter job) ==="
  local formatter scratch
  formatter="$(nix build "${REPO_ROOT}#formatter.${SYSTEM}" --no-link --print-out-paths)"
  scratch="$(mktemp -d)"
  git -C "${REPO_ROOT}" ls-files -z -co --exclude-standard |
    while IFS= read -r -d '' f; do
      if [ -e "${REPO_ROOT}/$f" ] || [ -L "${REPO_ROOT}/$f" ]; then printf '%s\0' "$f"; fi
    done |
    tar -C "${REPO_ROOT}" --null -T - -cf - | tar -C "${scratch}" -xf -
  git -C "${scratch}" init -q
  git -C "${scratch}" add -A
  (cd "${scratch}" && "${formatter}/bin/treefmt" >/dev/null)
  local changed
  changed="$(git -C "${scratch}" diff --name-only)"
  if [ -n "${changed}" ]; then
    git -C "${scratch}" --no-pager diff
    rm -rf "${scratch}"
    echo "${changed}" | sed 's/^/❌ unformatted: /'
    echo '❌ The CI Formatter job (.forgejo/workflows/lint.yaml) would fail. Run `nix fmt` and commit the result.' >&2
    return 1
  fi
  rm -rf "${scratch}"
  echo "✅ Formatting check passed."
  echo ""
}

function check_macos_defaults_drift() {
  local host
  host="$(hostname -s)"
  if [ -n "${GITHUB_ACTIONS:-}" ] || { [ -n "$PROFILE" ] && [ "$PROFILE" != "$host" ]; } || [[ " ${ROOT_CONFIGS} " != *" ${host} "* ]]; then
    echo "=== 🍎 Skipping macOS defaults drift (only for this host's own profile, outside CI) ==="
    echo ""
    return 0
  fi
  echo "=== 🍎 macOS defaults drift for ${host} (report only: the next switch writes these) ==="
  "${REPO_ROOT}/modules/system/macos-defaults.py" --profile "${host}" drift
  echo ""
}

function check_recipients() {
  echo "=== 🔐 Checking sops recipient drift against age key ledger ==="
  "${REPO_ROOT}/.agents/skills/credentials-manager/scripts/check-recipients.sh"
  echo ""
}

SCRIPT_TESTS_GATE_REGEX='(^|/)scripts/|^hooks/|^modules/claude/hooks/|\.sh$|\.py$|^modules/herdr/(attachments|graph|pr-state)/|^modules/herdr/config\.toml$|^\.forgejo/workflows/script-tests\.yaml$'

HERDR_TAPES_GATE_REGEX='^modules/herdr/|^tests/cli-shortcut-snapshot/|^\.agents/skills/cli-shortcut-snapshot/scripts/(run|rewrite-config)\.sh$'
SECRET_TAPES_GATE_REGEX='^\.agents/skills/credentials-manager/scripts/|^tests/cli-shortcut-snapshot/|^\.agents/skills/cli-shortcut-snapshot/scripts/(run|rewrite-config)\.sh$'

function has_changes_matching() {
  local gate_regex="$1"
  local changed=""
  if git -C "${REPO_ROOT}" rev-parse --verify origin/main >/dev/null 2>&1; then
    changed+="$(git -C "${REPO_ROOT}" diff --name-only origin/main...HEAD)"$'\n'
  fi
  changed+="$(git -C "${REPO_ROOT}" diff --name-only)"$'\n'
  changed+="$(git -C "${REPO_ROOT}" diff --cached --name-only)"$'\n'
  changed+="$(git -C "${REPO_ROOT}" ls-files --others --exclude-standard)"
  printf '%s\n' "$changed" | grep -qE "${gate_regex}"
}

function check_script_tests() {
  local mode="$1"
  if [ "$mode" = "skip" ]; then
    echo "=== 🧪 Skipping tracked *.test.sh (--skip-script-tests) ==="
    echo ""
    return 0
  fi
  if [ "$mode" = "auto" ]; then
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
      echo "=== 🧪 Skipping tracked *.test.sh in CI (covered by script-tests.yaml) ==="
      echo ""
      return 0
    fi
    if ! has_changes_matching "${SCRIPT_TESTS_GATE_REGEX}"; then
      echo "=== 🧪 Skipping tracked *.test.sh (no script changes; pass --script-tests to force) ==="
      echo ""
      return 0
    fi
  fi

  echo "=== 🧪 Running tracked *.test.sh ==="
  local test_path="${PATH}"
  if ! command -v sops >/dev/null 2>&1 || ! command -v age >/dev/null 2>&1; then
    local extra_path
    extra_path="$(nix build --inputs-from "${REPO_ROOT}" nixpkgs#sops nixpkgs#age --no-link --print-out-paths | sed 's|$|/bin|' | paste -sd: -)"
    test_path="${extra_path}:${test_path}"
  fi

  local jobs fail_dir
  jobs="$(sysctl -n hw.ncpu 2>/dev/null || echo 4)"
  if [ "$jobs" -gt 8 ]; then
    jobs=8
  fi
  fail_dir="$(mktemp -d)"

  (
    export PATH="${test_path}"
    export CHECK_SCRIPT_TESTS_FAIL_DIR="${fail_dir}"
    export GIT_CONFIG_GLOBAL=/dev/null
    git ls-files -z '*.test.sh' ':!:modules/agents/skills/bws/scripts/bws-agent.test.sh' |
      xargs -0 -P "${jobs}" -n 1 bash -c '
        t="$1"
        if out="$(python3 .agents/skills/verify-change/scripts/run-script-test.py "$t" 2>&1)"; then
          printf "  ✅ %s\n" "$t"
        else
          printf "  ❌ %s\n%s\n" "$t" "$out" >&2
          printf "%s\n" "$t" >"${CHECK_SCRIPT_TESTS_FAIL_DIR}/$(printf "%s" "$t" | tr "/" "_")"
        fi
      ' _
  )

  local failed_count
  failed_count="$(find "${fail_dir}" -type f | wc -l | xargs)"
  if [ "${failed_count}" -ne 0 ]; then
    echo "❌ ${failed_count} script test(s) failed:" >&2
    cat "${fail_dir}"/* | sed 's/^/  - /' >&2
    rm -rf "${fail_dir}"
    return 1
  fi
  rm -rf "${fail_dir}"
  echo "✅ All tracked script tests passed."
  echo ""
}

# Verify every module's declared expected-bins.txt binaries actually exist in
# a profile's built closure. Package attribute names don't always match their
# binary name (e.g. `ripgrep` -> `rg`), so this checks concrete binary names
# rather than trying to derive them from home.packages/environment.systemPackages.
# home-manager packages (home.packages) and nix-darwin packages
# (environment.systemPackages) land in different output paths -
# config.home-manager.users.<user>.home.path/bin and <system>/sw/bin
# respectively - confirmed empirically; both are checked.
# home.path is part of the system closure, so both are found from the already
# built system output; a separate `nix build` per user would re-evaluate the
# whole config (~12s each).
function check_expected_bins() {
  local flake_path=$1
  local config=$2
  local system_out=$3

  # Scope manifest discovery to this flake's own module tree: bootstrap has
  # a disjoint module tree (bootstrap/modules/) that never imports root
  # modules/, so checking root manifests against a bootstrap build (or vice
  # versa) would report false failures for modules that were never in scope.
  local modules_root
  if [ "$flake_path" = "." ]; then
    modules_root="${REPO_ROOT}/modules"
  else
    modules_root="${REPO_ROOT}/${flake_path#./}/modules"
  fi

  local manifests
  manifests=$(find "${modules_root}" -name "expected-bins.txt" -not -path "*/node_modules/*" -not -path "*/.git/*" 2>/dev/null | sort)
  if [ -z "$manifests" ]; then
    return 0
  fi

  echo "  --- 🔧 Checking expected binaries ---"
  local bin_dirs=("${system_out}/sw/bin")
  local hm_out
  for hm_out in $(nix path-info -r "$system_out" | grep -- '-home-manager-path$'); do
    bin_dirs+=("${hm_out}/bin")
  done

  local failed=0
  while IFS= read -r manifest; do
    [ -z "$manifest" ] && continue
    while IFS= read -r bin; do
      bin="${bin%%#*}"
      bin="$(echo "$bin" | xargs)"
      [ -z "$bin" ] && continue
      local found=0
      for dir in "${bin_dirs[@]}"; do
        if [ -e "${dir}/${bin}" ]; then
          found=1
          break
        fi
      done
      if [ "$found" -eq 0 ]; then
        echo "  ❌ missing expected binary '${bin}' (${manifest#"${REPO_ROOT}/"})"
        failed=1
      fi
    done <"$manifest"
  done <<<"$manifests"

  if [ "$failed" -eq 0 ]; then
    echo "  ✅ Expected binaries present."
  fi
  return $failed
}

# Flatten darwinConfigurations into fully-qualified config paths. Entries are
# either direct darwinSystem results (mac-mini-m4) or per-architecture attrsets
# (bootstrap.<arch>); resolving both here lets every downstream step use the
# uniform path <flake>#darwinConfigurations.<config>.<attr>.
function list_configs() {
  nix eval "${1}#darwinConfigurations" --apply '
    configs:
    let isConfig = v: v ? system;
        resolve = name:
          let v = configs.${name};
          in if isConfig v then [ name ]
             else map (sub: "${name}.${sub}")
               (builtins.filter (sub: isConfig v.${sub}) (builtins.attrNames v));
    in builtins.concatStringsSep " " (builtins.concatMap resolve (builtins.attrNames configs))
  ' --raw --impure
}

function build_dry_run() {
  local flake_path=$1
  local config=$2
  local profile="${config%%.*}"

  echo "=== 🏗️ Build: ${profile} (${flake_path}) ==="

  # Skip configs built for another architecture.
  local config_system
  config_system="$(nix eval "${flake_path}#darwinConfigurations.${config}.pkgs.system" --raw --impure 2>/dev/null || echo "$SYSTEM")"
  if [ "$config_system" != "$SYSTEM" ]; then
    echo "Skipping ${profile} (incompatible system: $config_system)"
    return 0
  fi

  local target="${flake_path}#darwinConfigurations.${config}.system"
  echo "Target: $target"
  # A real build instead of --dry-run: check_expected_bins needs the output,
  # and one build costs about the same as a dry-run plus a second evaluation.
  local system_out
  system_out=$(nix build "$target" --impure -L --keep-going --no-link --print-out-paths)
  echo "✅ $profile build passed."
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "${profile}=${system_out}" >>"$GITHUB_OUTPUT"
  fi

  check_expected_bins "$flake_path" "$config" "$system_out"
}

function on_exit() {
  local status=$?
  set +e
  if [ -n "${build_logs:-}" ]; then
    rm -rf "${build_logs}"
  fi
  if [ "${status}" -eq 0 ]; then
    return
  fi
  GIT_TERMINAL_PROMPT=0 git -C "${REPO_ROOT}" fetch --quiet origin main >/dev/null 2>&1
  local behind
  behind="$(git -C "${REPO_ROOT}" rev-list --count HEAD..origin/main 2>/dev/null)"
  if [ "${behind:-0}" -ne 0 ]; then
    echo "⚠️ HEAD is ${behind} commit(s) behind origin/main: rebase onto origin/main and re-run before investigating, main may already hold the fix." >&2
  fi
}

# --- Main Execution ---

# 0. Ensure Nix SSL cert exists (required to reach binary caches)
if [ -f /etc/nix/nix.conf ] && grep -q 'ssl-cert-file' /etc/nix/nix.conf; then
  CERT_FILE=$(grep 'ssl-cert-file' /etc/nix/nix.conf | awk '{print $3}')
  if [ -n "$CERT_FILE" ] && [ ! -f "$CERT_FILE" ]; then
    echo "=== 🔐 Regenerating missing Nix SSL cert: $CERT_FILE ==="
    security export -t certs -f pemseq \
      -k /System/Library/Keychains/SystemRootCertificates.keychain \
      -o /tmp/nix-certs-root.pem
    security export -t certs -f pemseq \
      -k /Library/Keychains/System.keychain \
      -o /tmp/nix-certs-system.pem 2>/dev/null || cp /dev/null /tmp/nix-certs-system.pem
    cat /tmp/nix-certs-root.pem /tmp/nix-certs-system.pem | sudo tee "$CERT_FILE" >/dev/null
    rm -f /tmp/nix-certs-root.pem /tmp/nix-certs-system.pem
    echo "✅ SSL cert regenerated."
  fi
fi

SCRIPT_TESTS_MODE="auto"
BUILD=1
PROFILE=""
while [ "$#" -gt 0 ]; do
  case "$1" in
  --script-tests)
    SCRIPT_TESTS_MODE="force"
    ;;
  --skip-script-tests)
    SCRIPT_TESTS_MODE="skip"
    ;;
  --no-build)
    BUILD=0
    ;;
  -*)
    echo "❌ Unknown option: $1" >&2
    echo "Usage: $0 [--script-tests|--skip-script-tests] [--no-build | profile]" >&2
    exit 1
    ;;
  *)
    if [ -n "$PROFILE" ]; then
      echo "❌ Unexpected extra argument: $1" >&2
      echo "Usage: $0 [--script-tests|--skip-script-tests] [--no-build | profile]" >&2
      exit 1
    fi
    PROFILE="$1"
    ;;
  esac
  shift
done
if [ "$BUILD" -eq 0 ] && [ -n "$PROFILE" ]; then
  echo "❌ --no-build skips every profile build; drop '${PROFILE}' or --no-build." >&2
  exit 1
fi

trap on_exit EXIT

check_untracked_files

# 1. Syntax check
check_syntax
echo ""

# 2. Package by Feature structure check
check_structure
echo ""

# 2.5. Markdown file references (links, not inline code; no broken targets)
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  echo "=== 🔗 Skipping markdown file references (enforced by lint.yaml in CI) ==="
  echo ""
else
  check_md_links
fi

# 2.52. Skill scripts nothing calls
check_unreferenced_scripts

check_tracing_capture
check_skill_frontmatter
check_grafana_dashboards
check_prometheus_rules

# 2.55. comin-incompatible override inputs
check_no_override_input

# 2.56. downstream consuming-flake names
check_no_downstream_names
check_drv_call_sites

check_agent_hook_parity
check_agent_config_parity
check_herdr_config

if [ -n "${GITHUB_ACTIONS:-}" ]; then
  echo "=== 🎨 Skipping formatting check (enforced by lint.yaml in CI) ==="
  echo ""
else
  check_formatting
fi

# 2.6. Sops recipient check against the age key ledger
check_recipients

# 2.7. Tracked *.test.sh scripts (auto when scripts changed locally; --script-tests to force)
check_script_tests "${SCRIPT_TESTS_MODE}"

# 3. Build every compatible profile (or only the one given as [profile])
if [ "$BUILD" -eq 0 ]; then
  echo "=== 🏗️ Skipping profile builds (--no-build; verify.yaml builds every profile on push) ==="
  check_shortcut_tapes
  echo "🎉 Static checks passed. Push and let CI build the profiles."
  exit 0
fi
echo "=== 📋 Discovering profiles in root flake ==="
ROOT_CONFIGS=$(list_configs ".")
echo "Found: $ROOT_CONFIGS"
build_logs="$(mktemp -d)"
build_configs=()
build_pids=()
for config in $ROOT_CONFIGS; do
  if [ -n "$PROFILE" ] && [ "${config%%.*}" != "$PROFILE" ]; then
    continue
  fi
  build_dry_run "." "$config" >"${build_logs}/${config}.log" 2>&1 &
  build_configs+=("$config")
  build_pids+=("$!")
done
if [ "${#build_configs[@]}" -eq 0 ]; then
  echo "❌ Unknown profile '${PROFILE}'. Available: ${ROOT_CONFIGS}"
  exit 1
fi
echo "Building in parallel: ${build_configs[*]}"
failed_builds=()
for i in "${!build_configs[@]}"; do
  wait "${build_pids[$i]}" || failed_builds+=("${build_configs[$i]}")
  cat "${build_logs}/${build_configs[$i]}.log"
  echo ""
done
if [ "${#failed_builds[@]}" -ne 0 ]; then
  printf '❌ Build failed: %s\n' "${failed_builds[@]}" >&2
  exit 1
fi

check_macos_defaults_drift
check_shortcut_tapes

echo "🎉 All checks passed! You are safe to commit."
