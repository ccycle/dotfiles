#!/usr/bin/env bash
# Orchestrates the Monitoring E2E suite: brings up the isolated stack
# (scripts/stack.sh), runs the Playwright spec against it, publishes the
# HTML+trace report, then tears the stack down. See
# modules/monitoring/tests/e2e/design.md for the full rationale.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
E2E_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(git -C "$E2E_DIR" rev-parse --show-toplevel)"
STACK="$SCRIPT_DIR/stack.sh"
# shellcheck source=../../../../static-reports/tests/lib/e2e-reports.sh
source "$SCRIPT_DIR/../../../../static-reports/tests/lib/e2e-reports.sh"
ENV_FILE="$E2E_DIR/.env"
SERVICE_NAME="monitoring"

if [ $# -gt 0 ]; then
  echo "Unknown option: $1" >&2
  echo "Usage: $0" >&2
  exit 1
fi

cleanup() {
  publish_e2e_report "$REPO_ROOT" "$SERVICE_NAME" "$E2E_DIR/test-results/html" "e2e-monitoring"
  # teardown, not down: nothing here needs a one-time manual bootstrap
  # worth preserving between runs - Grafana's local admin is created
  # fresh by its own GF_SECURITY_ADMIN_* env vars every start. See
  # design.md.
  "$STACK" teardown
}
trap cleanup EXIT

"$STACK" up
set -a
# shellcheck disable=SC1090
source "$ENV_FILE"
set +a

cd "$E2E_DIR"
if [ ! -d node_modules ]; then
  echo "[e2e-monitoring] installing npm dependencies (first run)..." >&2
  nix develop "$REPO_ROOT#e2e" -c npm install
fi
nix develop "$REPO_ROOT#e2e" -c npx playwright test
