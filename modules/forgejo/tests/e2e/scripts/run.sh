#!/usr/bin/env bash
# Orchestrates the Forgejo E2E suite: brings up the isolated stack
# (scripts/stack.sh), runs the Playwright spec against it, publishes the
# HTML+trace report, then tears the stack down. See
# modules/forgejo/tests/e2e/design.md for the full rationale.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
E2E_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(git -C "$E2E_DIR" rev-parse --show-toplevel)"
STACK="$SCRIPT_DIR/stack.sh"
# shellcheck source=../../../../static-reports/tests/lib/e2e-reports.sh
source "$SCRIPT_DIR/../../../../static-reports/tests/lib/e2e-reports.sh"
ENV_FILE="$E2E_DIR/.env"
SERVICE_NAME="forgejo"

if [ $# -gt 0 ]; then
  echo "Unknown option: $1" >&2
  echo "Usage: $0" >&2
  exit 1
fi

cleanup() {
  publish_e2e_report "$REPO_ROOT" "$SERVICE_NAME" "$E2E_DIR/test-results/html" "e2e-forgejo"
  # teardown, not down: nothing here needs an expensive one-time manual
  # bootstrap worth preserving between runs (unlike modules/opencloud/tests/e2e's OpenCloud
  # suite) - leftover state would instead just make the next run's
  # `admin user create` fail on a duplicate user. See design.md.
  "$STACK" teardown
}
trap cleanup EXIT

"$STACK" up
set -a
# shellcheck disable=SC1090
source "$ENV_FILE"
set +a

export FORGEJO_COMPOSE_FILE="$REPO_ROOT/modules/forgejo/compose.yaml"
export FORGEJO_OVERRIDE_COMPOSE_FILE="$E2E_DIR/fixtures/forgejo.override.yaml"
export FORGEJO_ENV_FILE="$ENV_FILE"
export FORGEJO_STATE_DIR="$E2E_DIR/.state"

cd "$E2E_DIR"
if [ ! -d node_modules ]; then
  echo "[e2e-forgejo] installing npm dependencies (first run)..." >&2
  nix develop "$REPO_ROOT#e2e" -c npm install
fi
nix develop "$REPO_ROOT#e2e" -c npx playwright test
