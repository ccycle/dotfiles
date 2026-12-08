#!/usr/bin/env bash
monitoring_network=monitoring_default

recipe_start() {
  local name="$1" url="$2" root="$3"
  shift 3
  docker network inspect "$monitoring_network" >/dev/null 2>&1 ||
    die "docker network $monitoring_network not found: the monitoring stack is not running on this host"
  local image
  image="$(yq -r '.services.grafana.image' "$root/modules/monitoring/compose.yaml")"
  docker run -d --name "$name" "$@" \
    -e "GF_SERVER_ROOT_URL=$url" \
    -e GF_AUTH_ANONYMOUS_ENABLED=true -e GF_AUTH_ANONYMOUS_ORG_ROLE=Viewer \
    -e GF_AUTH_DISABLE_LOGIN_FORM=true -e GF_AUTH_BASIC_ENABLED=false \
    -v "$root/modules/monitoring/grafana/provisioning:/etc/grafana/provisioning:ro" \
    -v "$root/modules/monitoring/grafana/dashboards:/var/lib/grafana/dashboards:ro" \
    "$image" >/dev/null
  docker network connect "$monitoring_network" "$name"
}
