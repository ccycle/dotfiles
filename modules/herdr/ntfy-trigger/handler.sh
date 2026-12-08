: "${EXPECTED_TOPIC:?}" "${DISPATCH:?}" "${REPO_DIR:?}" "${STATE_DIR:?}" "${DEDUPE_SECONDS:?}" "${PROMPT_TEMPLATE:?}"
: "${NTFY_TOPIC:?}" "${NTFY_MESSAGE:?}"

[ "$NTFY_TOPIC" = "$EXPECTED_TOPIC" ] || exit 0
[ "$(head -n1 <<<"$NTFY_MESSAGE")" = "Status: Firing" ] || exit 0

mkdir -p "$STATE_DIR"
new=()
while IFS= read -r alert; do
  if [ -z "$(find "$STATE_DIR" -maxdepth 1 -name "$alert" -mmin "-$((DEDUPE_SECONDS / 60))")" ]; then
    new+=("$alert")
  fi
done < <(sed -n 's/^Alert: \([A-Za-z0-9_]\{1,64\}\)$/\1/p' <<<"$NTFY_MESSAGE" | sort -u)
[ "${#new[@]}" -gt 0 ] || exit 0

stamps=()
for alert in "${new[@]}"; do stamps+=("$STATE_DIR/$alert"); done
touch "${stamps[@]}"
prompt=$(mktemp)
dispatched=0
cleanup() {
  rm -f "$prompt"
  if [ "$dispatched" = 0 ]; then rm -f "${stamps[@]}"; fi
}
trap cleanup EXIT

digest=$(printf '%s\n' "${new[@]}" | sha256sum)
first=$(tr 'A-Z_' 'a-z-' <<<"${new[0]}")
branch="alert-${first:0:16}-${digest:0:8}"

template=$(<"$PROMPT_TEMPLATE")
printf '%s\n' "${template//@ALERTS@/$(printf -- '- %s\n' "${new[@]}")}" >"$prompt"

cd "$REPO_DIR"
base=$(git symbolic-ref --short refs/remotes/origin/HEAD | sed 's|^origin/||')
"$DISPATCH" --name "$branch" --prompt-file "$prompt" --base "$base" --kind claude
dispatched=1
