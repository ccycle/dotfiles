#!/usr/bin/env bash
set -euo pipefail

: "${HEALTH_GATE_MODE:?HEALTH_GATE_MODE must be dry-run or enforce}"
: "${SOAK_SECONDS:?SOAK_SECONDS is required}"
: "${PROFILE:?PROFILE (the nix-darwin system profile link) is required}"
: "${STATE_DIR:?STATE_DIR is required}"
: "${TEXTFILE_DIR:?TEXTFILE_DIR is required}"
: "${PROM_URL:?PROM_URL is required}"
: "${DARWIN_REBUILD:?DARWIN_REBUILD is required}"
ON_ROLLBACK_COMMAND="${ON_ROLLBACK_COMMAND-}"

case "$HEALTH_GATE_MODE" in
dry-run | enforce) ;;
*)
  echo "HEALTH_GATE_MODE must be dry-run or enforce, got: $HEALTH_GATE_MODE" >&2
  exit 1
  ;;
esac

state="$STATE_DIR/state.json"
mkdir -p "$STATE_DIR" "$TEXTFILE_DIR"
[ -e "$state" ] || echo '{}' >"$state"
now=$(date +%s)
profile_dir=$(dirname "$PROFILE")
link=$(readlink "$PROFILE")
current=$(readlink -f "$PROFILE")
[[ $link =~ -([0-9]+)-link$ ]] || {
  echo "cannot read a generation number from $PROFILE -> $link" >&2
  exit 1
}
gen=${BASH_REMATCH[1]}
age=$((now - $(stat -c %Y "$profile_dir/$link")))
status=

log() { echo "$(date -u +%FT%TZ) comin-health-gate[$HEALTH_GATE_MODE]: $*"; }
get() { jq -r "$@" "$state"; }
put() { jq "$@" "$state" >"$state.tmp" && mv "$state.tmp" "$state"; }

query() {
  curl -fsS --max-time 10 --get --data-urlencode "query=$2" "$PROM_URL/api/v1/query" |
    jq -r --arg c "$1" '.data.result[] | "\($c) \(.metric | to_entries | sort_by(.key) | map("\(.key)=\(.value)") | join(","))"' ||
    echo "$1 query-failed"
}

failing() {
  {
    query probe 'probe_success{peer=""} == 0'
    query launchd 'launchd_job_loaded{peer=""} == 0 or launchd_job_running{keepalive="true",peer=""} == 0'
    query container 'changes(container_start_time_seconds{container_label_com_docker_compose_project!="",peer=""}[30m]) > 2'
    query alert 'ALERTS{alertstate="firing",severity="critical",peer=""}'
  } | sort -u
}

refresh_baseline() { put --argjson b "$(failing | jq -R . | jq -s .)" '.baseline = $b'; }

adopt() {
  put --arg p "$current" --arg g "$gen" '.verified_path = $p | .verified_gen = $g | .candidate = null'
  refresh_baseline
  status=verified
  log "generation $gen ($current) is now the known-good generation: $1"
}

rollback() {
  local vgen vpath
  vgen=$(get '.verified_gen')
  vpath=$(get '.verified_path')
  if [ "$(readlink -f "$profile_dir/system-$vgen-link" 2>/dev/null)" != "$vpath" ]; then
    log "rollback target generation $vgen no longer points at $vpath; not rolling back"
    status=error
    return
  fi
  if [ "$HEALTH_GATE_MODE" = dry-run ]; then
    log "dry-run: would run $DARWIN_REBUILD --switch-generation $vgen"
    return
  fi
  log "running $DARWIN_REBUILD --switch-generation $vgen"
  if ! "$DARWIN_REBUILD" --switch-generation "$vgen"; then
    log "darwin-rebuild --switch-generation $vgen failed"
    status=error
    return
  fi
  [ -n "$ON_ROLLBACK_COMMAND" ] || return 0
  if ! COMIN_HEALTH_GATE_FAILED_GENERATION="$gen" \
    COMIN_HEALTH_GATE_FAILED_PATH="$current" \
    COMIN_HEALTH_GATE_FAILED_REVISION="$(jq -r '.configurationRevision // ""' "$current/darwin-version.json" 2>/dev/null)" \
    COMIN_HEALTH_GATE_ROLLBACK_GENERATION="$vgen" \
    COMIN_HEALTH_GATE_REASONS="$1" \
    bash -c "$ON_ROLLBACK_COMMAND"; then
    log "onRollbackCommand failed"
  fi
}

if [ "$(get '.verified_path // ""')" = "" ]; then
  adopt "no generation verified before"
elif [ "$current" = "$(get '.verified_path')" ]; then
  status=verified
  refresh_baseline
elif [ "$(get --arg c "$current" '(.failed // []) | index([$c]) != null')" = true ]; then
  status=failed
  refresh_baseline
  log "generation $gen already failed the gate once; leaving it for a human"
elif [ "$age" -lt "$SOAK_SECONDS" ]; then
  status=soaking
  put --arg p "$current" '.candidate = $p'
elif [ "$(get '.candidate // ""')" != "$current" ]; then
  adopt "first seen after its soak window ended, so there is no pre-deploy baseline to judge it against"
else
  new=$(comm -13 <(get '(.baseline // [])[]' | sort) <(failing))
  if [ -z "$new" ]; then
    adopt "passed a ${SOAK_SECONDS}s soak"
  else
    status=failed
    log "generation $gen failed its soak; new failures:"
    printf '%s\n' "$new" | sed 's/^/  /'
    put --arg p "$current" --arg m "$HEALTH_GATE_MODE" \
      '.failed = ((.failed // []) + [$p]) | .candidate = null | .rollbacks[$m] = ((.rollbacks[$m] // 0) + 1)'
    rollback "$new"
  fi
fi

out="$TEXTFILE_DIR/comin_health_gate.prom"
{
  echo "# HELP comin_health_gate_last_run_timestamp_seconds When the comin health gate last finished a run."
  echo "# TYPE comin_health_gate_last_run_timestamp_seconds gauge"
  echo "comin_health_gate_last_run_timestamp_seconds $now"
  echo "# HELP comin_health_gate_status 1 for the gate's current state of the active system generation."
  echo "# TYPE comin_health_gate_status gauge"
  for s in verified soaking failed error; do
    echo "comin_health_gate_status{mode=\"$HEALTH_GATE_MODE\",state=\"$s\"} $([ "$s" = "$status" ] && echo 1 || echo 0)"
  done
  echo "# HELP comin_auto_rollback_total Generations that failed the soak (enforce: rolled back; dry-run: would have)."
  echo "# TYPE comin_auto_rollback_total counter"
  for m in dry-run enforce; do
    echo "comin_auto_rollback_total{mode=\"$m\"} $(get --arg m "$m" '.rollbacks[$m] // 0')"
  done
} >"$out.tmp"
mv "$out.tmp" "$out"
