: "${DISABLED_FLAG:?}" "${CHOICE_FILE:?}" "${DEFAULT_CHOICE:?}" "${LOCAL_MODEL:?}" "${LOCAL_BASE_URL:?}"
: "${EXPECTED_TOPIC:?}" "${DISPATCH:?}" "${REPO_DIR:?}" "${STATE_DIR:?}" "${DEDUPE_SECONDS:?}" "${PROMPT_TEMPLATE:?}" "${LOCAL_HOST:?}"
: "${PEER_HOSTS?}"
: "${NTFY_TOPIC:?}" "${NTFY_MESSAGE:?}"

[ "$NTFY_TOPIC" = "$EXPECTED_TOPIC" ] || exit 0
[ "$(head -n1 <<<"$NTFY_MESSAGE")" = "Status: Firing" ] || exit 0

mkdir -p "$STATE_DIR"
read -ra peers <<<"$PEER_HOSTS"
monitored=("$LOCAL_HOST" "${peers[@]}")
pairs=()
alert=""
host=""
emit() {
  if [ -n "$alert" ]; then pairs+=("${host:-unknown} $alert"); fi
  alert=""
  host=""
}
while IFS= read -r line; do
  if [[ $line =~ ^Alert:\ ([A-Za-z0-9_]{1,64})$ ]]; then
    emit
    alert=${BASH_REMATCH[1]}
  elif [[ -n $alert && -z $host && $line =~ ^Source:\ https://prometheus\.([a-z0-9-]{1,63})\.internal/ ]]; then
    case " ${monitored[*]} " in *" ${BASH_REMATCH[1]} "*) host=${BASH_REMATCH[1]} ;; esac
  fi
done <<<"$NTFY_MESSAGE"
emit
[ "${#pairs[@]}" -gt 0 ] || exit 0

if [ -e "$DISABLED_FLAG" ]; then
  skipped=$(printf '%s, ' "${pairs[@]}")
  echo "$(date -u +%FT%TZ) herdr-ntfy-trigger: paused ($DISABLED_FLAG exists); not starting an agent for: ${skipped%, }" >&2
  exit 0
fi

new=()
while read -r host alert; do
  if [ -z "$(find "$STATE_DIR" -maxdepth 1 -name "$host.$alert" -mmin "-$((DEDUPE_SECONDS / 60))")" ]; then
    new+=("$host $alert")
  fi
done < <(printf '%s\n' "${pairs[@]}" | sort -u)
[ "${#new[@]}" -gt 0 ] || exit 0

local_llm_ready() {
  local models
  models=$(curl -fsS --max-time 5 "${LOCAL_BASE_URL%/}/models" 2>/dev/null) || return 1
  jq -e --arg m "$LOCAL_MODEL" 'any(.data[]?; .id == $m)' <<<"$models" >/dev/null
}

dispatch_args=()
resolve_dispatch_args() {
  case "$1" in
  local-pi)
    if local_llm_ready; then
      dispatch_args=(--kind pi --model "$LOCAL_MODEL")
    else
      echo "$(date -u +%FT%TZ) herdr-ntfy-trigger: local LLM ($LOCAL_MODEL at $LOCAL_BASE_URL) unavailable; falling back to claude" >&2
      dispatch_args=(--kind claude)
    fi
    ;;
  local-pi-only)
    dispatch_args=(--kind pi --model "$LOCAL_MODEL")
    ;;
  auto)
    dispatch_args=(--weight light)
    ;;
  claude)
    dispatch_args=(--kind claude)
    ;;
  *)
    return 1
    ;;
  esac
}

choice=$DEFAULT_CHOICE
if [ -r "$CHOICE_FILE" ]; then
  saved=$(tr -d '[:space:]' <"$CHOICE_FILE")
  [ -z "$saved" ] || choice=$saved
fi
if ! resolve_dispatch_args "$choice"; then
  echo "$(date -u +%FT%TZ) herdr-ntfy-trigger: unknown choice '$choice' in $CHOICE_FILE; falling back to $DEFAULT_CHOICE" >&2
  resolve_dispatch_args "$DEFAULT_CHOICE" || {
    echo "$(date -u +%FT%TZ) herdr-ntfy-trigger: invalid DEFAULT_CHOICE '$DEFAULT_CHOICE'" >&2
    exit 1
  }
fi

stamps=()
for entry in "${new[@]}"; do stamps+=("$STATE_DIR/${entry% *}.${entry#* }"); done
touch "${stamps[@]}"
prompt=$(mktemp)
dispatched=0
cleanup() {
  rm -f "$prompt"
  if [ "$dispatched" = 0 ]; then rm -f "${stamps[@]}"; fi
}
trap cleanup EXIT

digest=$(printf '%s\n' "${new[@]}" | sha256sum)
first=$(tr 'A-Z_' 'a-z-' <<<"${new[0]#* }")
branch="alert-${first:0:16}-${digest:0:8}"

alert_lines=$(for entry in "${new[@]}"; do printf -- '- %s (raised on: %s)\n' "${entry#* }" "${entry% *}"; done)
queried=$(printf '%s\n' "${new[@]}" | cut -d' ' -f1 | sort -u)
if grep -qx unknown <<<"$queried"; then queried=$(printf '%s\n' "${monitored[@]}"); fi
prometheus_lines=$(
  while read -r host; do
    if [ "$host" = "$LOCAL_HOST" ]; then
      printf -- '- %s: curl -s http://127.0.0.1:9090/api/v1/alerts\n' "$host"
    else
      printf -- '- %s: curl -s --cacert modules/monitoring/ca/%s-root.pem https://prometheus.%s.internal/api/v1/alerts\n' "$host" "$host" "$host"
    fi
  done <<<"$queried"
)
template=$(<"$PROMPT_TEMPLATE")
template=${template//@ALERTS@/$alert_lines}
printf '%s\n' "${template//@PROMETHEUS@/$prometheus_lines}" >"$prompt"

cd "$REPO_DIR"
base=$(git symbolic-ref --short refs/remotes/origin/HEAD | sed 's|^origin/||')
summary_items=$(printf '%s, ' "${new[@]}")
"$DISPATCH" --name "$branch" --prompt-file "$prompt" --base "$base" "${dispatch_args[@]}" --summary "Alert: ${summary_items%, }"
dispatched=1
