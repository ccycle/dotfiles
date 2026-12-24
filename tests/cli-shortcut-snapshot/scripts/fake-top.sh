#!/usr/bin/env bash
set -euo pipefail

dir=$(mktemp -d)
real=$(command -v herdr)
mkdir "$dir/bin" "$dir/state"
cat >"$dir/bin/herdr" <<STUB
#!/bin/sh
case "\$1 \$2" in
"workspace list") echo '{"result":{"workspaces":[{"label":"top","workspace_id":"w9"}]}}' ;;
"agent list") echo '{"result":{"agents":[{"workspace_id":"w9","pane_id":"w9:p1","name":"top"}]}}' ;;
"tab create") echo '{"result":{"root_pane":{"pane_id":"w9:p2"}}}' ;;
"agent start") echo '{}' ;;
"agent prompt") echo "sent to top: \$4" >>"$dir/sent" ;;
*) exec "$real" "\$@" ;;
esac
STUB
chmod +x "$dir/bin/herdr"
printf 'export PATH=%q:$PATH XDG_STATE_HOME=%q SENT=%q\n' "$dir/bin" "$dir/state" "$dir/sent"
