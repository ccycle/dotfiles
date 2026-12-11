#!/usr/bin/env bash
set -euo pipefail

CLASSIFY="$(cd "$(dirname "$0")" && pwd)/classify-pr.sh"
SANDBOX="$(mktemp -d)"
trap 'rm -rf "$SANDBOX"' EXIT
failures=0

expect() {
  local want=$1 name=$2 got
  shift 2
  got=$(printf '%s\n' "$@" | env -u AUTOMERGE_LLM_HOOK ${HOOK:+AUTOMERGE_LLM_HOOK="$HOOK"} bash "$CLASSIFY" 2>/dev/null)
  if [ "$got" = "$want" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: want $want, got $got"
    failures=$((failures + 1))
  fi
}

expect A "monitoring dashboard" modules/monitoring/grafana/dashboards/forgejo-health.json
expect A "monitoring rules and their tests" modules/monitoring/prometheus-rules.yml modules/monitoring/tests/rules/forgejo.test.yml
expect A "scrape config" modules/monitoring/scrape/forgejo.yml
expect A "test suite in a feature module" modules/immich/tests/e2e/login.spec.ts
expect A "test script" modules/llm-server/self-healing/scripts/propose-fix.test.sh
expect A "benchmark script" modules/llm-server/scripts/mtplx-bench.py

expect B "unknown path fails closed" modules/immich/compose.yaml
expect B "one unknown path taints an otherwise eligible PR" modules/monitoring/scrape/forgejo.yml README.md
expect B "empty change set" ""
expect B "monitoring module wiring stays human" modules/monitoring/darwin.nix
expect B "alert routing stays human" modules/monitoring/alertmanager.yml

expect B "denylist wins over tests/ allowlist" modules/zsh/tests/prompt.test.sh
expect B "denylist wins for herdr keybinds" modules/herdr/config.toml
expect B "UX module" modules/ghostty/config
expect B "trust root: comin" modules/comin/darwin.nix
expect B "trust root: tailscale ACL" modules/tailscale/policy.hujson
expect B "trust root: CI workflows" .forgejo/workflows/verify.yaml
expect B "trust root: agent permissions" modules/claude/settings.json

expect B "self-modification: classifier" modules/forgejo/automerge-gate/classify-pr.sh
expect B "self-modification: classifier tests" modules/forgejo/automerge-gate/classify-pr.test.sh
expect B "self-modification: daemon module" modules/forgejo/automerge-gate/darwin.nix

expect B "secrets in an eligible directory" modules/monitoring/tests/secrets.yaml
expect B "per-host secrets" modules/monitoring/secrets-mac-mini-m4-pro.yaml
expect B "root secrets file" secrets.yaml
expect B "sops recipients" .sops.yaml

expect B "git-quoted path with a newline" '"modules/zsh/x\nmodules/monitoring/tests/y"'

printf '#!/bin/sh\ncat >/dev/null\necho A\n' >"$SANDBOX/keep"
printf '#!/bin/sh\ncat >/dev/null\necho B\n' >"$SANDBOX/escalate"
printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/broken"
chmod +x "$SANDBOX"/keep "$SANDBOX"/escalate "$SANDBOX"/broken

HOOK=$SANDBOX/keep expect A "LLM hook keeps lane A" modules/monitoring/scrape/forgejo.yml
HOOK=$SANDBOX/escalate expect B "LLM hook escalates to lane B" modules/monitoring/scrape/forgejo.yml
HOOK=$SANDBOX/broken expect B "failing LLM hook escalates" modules/monitoring/scrape/forgejo.yml
HOOK=$SANDBOX/keep expect B "LLM hook cannot downgrade lane B" modules/zsh/zshrc

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
