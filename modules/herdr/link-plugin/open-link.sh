#!/usr/bin/env bash
set -euo pipefail

herdr=${HERDR_BIN_PATH:?HERDR_BIN_PATH is not set; run this as a herdr plugin action}
url=${HERDR_PLUGIN_CLICKED_URL:?HERDR_PLUGIN_CLICKED_URL is not set; this action only handles link clicks}

prefix='^(herdr://|https?://herdr\.invalid/)'
re_workspace="${prefix}workspace/([A-Za-z0-9._-]{1,64})$"
re_agent="${prefix}agent/([a-z][a-z0-9_-]{0,31})$"

if [[ $url =~ $re_workspace ]]; then
  label=${BASH_REMATCH[2]}
  ids=$("$herdr" workspace list | jq -r --arg l "$label" '[.result.workspaces[] | select(.label == $l) | .workspace_id] | @tsv')
  case $(wc -w <<<"$ids" | tr -d ' ') in
  1) exec "$herdr" workspace focus "$ids" ;;
  0)
    echo "herdr-links: no workspace labelled '$label'" >&2
    exit 2
    ;;
  *)
    echo "herdr-links: label '$label' matches several workspaces ($ids)" >&2
    exit 3
    ;;
  esac
elif [[ $url =~ $re_agent ]]; then
  exec "$herdr" agent focus "${BASH_REMATCH[2]}"
else
  echo "herdr-links: rejected URL; expected herdr://workspace/<label> or herdr://agent/<name>" >&2
  exit 64
fi
