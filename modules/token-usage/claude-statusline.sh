out_dir=${1:?usage: claude-statusline <textfile-dir> <quota-header-file>}
header=${2:?usage: claude-statusline <textfile-dir> <quota-header-file>}
input=$(cat)

windows='.rate_limits // {} | to_entries[]
  | select(.value.used_percentage != null)
  | select(.key == "five_hour" or .key == "seven_day")
  | .key = {five_hour: "5h", seven_day: "weekly"}[.key]'

prom=$(jq -r "$windows"' | "{agent=\"claude-code\",group=\"claude\",window=\"\(.key)\"}" as $l
  | "agent_quota_remaining_ratio\($l) \(1 - .value.used_percentage / 100)",
    (.value.resets_at // empty | "agent_quota_resets_at_seconds\($l) \(.)")' <<<"$input")

if [ -n "$prom" ]; then
  tmp="$out_dir/.claude_code_quota.prom.$$"
  {
    cat "$header"
    printf '%s\n' "$prom"
  } >"$tmp"
  mv "$tmp" "$out_dir/claude_code_quota.prom"
fi

jq -r '['"$windows"' | "\(.key) \(.value.used_percentage | round)%"] | join(" · ")' <<<"$input"
