#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
python3 -I - <<'PY'
import sys

sys.path.insert(0, ".")
import measure

assert measure.verdict("deployments", 5, 8) == "improved"
assert measure.verdict("deployments", 8, 5) == "worse"
assert measure.verdict("lead_time_median_hours", 5, 8) == "worse"
assert measure.verdict("change_failure_rate", 0.4, 0.2) == "improved"
assert measure.verdict("rework_rate", 0.2, 0.2) == "flat"
assert measure.verdict("time_to_restore_median_hours", None, 1) == "no_data"
assert measure.verdict("endpoints_probed_ratio", 0.5, 0.9) == "improved"
print("ok")
PY
