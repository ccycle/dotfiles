#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

hits="$(git grep --untracked -nE -- 'subscriber::(set|with)_default\(|\.set_default\(\)' -- 'modules/*.rs' || true)"
if [ -n "${hits}" ]; then
  echo "${hits}" | sed 's/^/  /' >&2
  echo "Tracing capture check failed: a thread-local tracing subscriber (set_default/with_default) is installed." >&2
  echo 'A thread-local subscriber misses events from other threads and callsites cached by parallel tests, so a test asserting on its output passes locally and captures nothing in the Nix checkPhase. Inject the log sink into the code under test instead (e.g. build_router_with_access_log(state, sink) in modules/herdr/gemini-mcp/src/main.rs).' >&2
  exit 1
fi
echo "Tracing capture check passed."
