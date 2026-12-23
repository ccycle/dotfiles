#!/usr/bin/env bash
set -euo pipefail

workspace=${HERDR_WORKSPACE_ID:?HERDR_WORKSPACE_ID is not set; run this as a herdr plugin event hook}
exec herdr-contents sync --workspace "$workspace"
