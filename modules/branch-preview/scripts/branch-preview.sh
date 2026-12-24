#!/usr/bin/env bash
set -euo pipefail

die() {
  echo "branch-preview: $*" >&2
  exit 1
}

usage() {
  echo "usage: branch-preview.sh up <service> | down [<service>] | list   (services: $(jq -r 'keys | join(", ")' "$module_dir/services.json"))" >&2
  exit 2
}

module_dir="$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)"
router_port="$(tr -d '[:space:]' <"$module_dir/router-port")"
router_name="branch-preview-router"
network="branch-preview"
host_name="$(scutil --get LocalHostName 2>/dev/null || hostname -s)"

branch_slug() {
  local branch
  branch="$(git rev-parse --abbrev-ref HEAD)"
  [ "$branch" != HEAD ] || die "detached HEAD: check out a branch first"
  printf '%s' "$branch" | tr '[:upper:]' '[:lower:]' | tr -c 'a-z0-9' '-' | sed -E 's/-+/-/g; s/^-//; s/-$//' | cut -c1-50 | sed -E 's/-$//'
}

ensure_router() {
  local state_dir="${XDG_STATE_HOME:?XDG_STATE_HOME must be set}/branch-preview"
  mkdir -p "$state_dir"
  jq -r 'to_entries[] | "\(.key) \(.value.port);"' "$module_dir/services.json" >"$state_dir/service-ports.map"
  docker network inspect "$network" >/dev/null 2>&1 || docker network create "$network" >/dev/null
  if [ "$(docker inspect --format '{{.State.Running}}' "$router_name" 2>/dev/null || true)" = true ]; then
    docker exec "$router_name" nginx -s reload >/dev/null 2>&1
    return
  fi
  docker rm -f "$router_name" >/dev/null 2>&1 || true
  docker run -d --name "$router_name" --network "$network" --restart unless-stopped \
    -p "127.0.0.1:$router_port:80" \
    -v "$module_dir/router.conf:/etc/nginx/conf.d/default.conf:ro" \
    -v "$state_dir/service-ports.map:/etc/nginx/service-ports.map:ro" \
    nginx:alpine >/dev/null
}

up() {
  local service="${1:-}" slug host
  [ -n "$service" ] || usage
  [ -f "$module_dir/scripts/recipes/$service.sh" ] || die "no recipe for service '$service'"
  slug="$(branch_slug)"
  [ -n "$slug" ] || die "branch name has no letters or digits"
  host="$slug.$service.$host_name.internal"

  local root name url
  root="$(git rev-parse --show-toplevel)"
  name="preview-$service-$slug"
  url="https://$host"
  local -a docker_flags=(--network "$network" --label "branch-preview.service=$service" --label "branch-preview.slug=$slug" --label "branch-preview.worktree=$root")

  local existing_root
  existing_root="$(docker inspect --format '{{index .Config.Labels "branch-preview.worktree"}}' "$name" 2>/dev/null || true)"
  [ -z "$existing_root" ] || [ "$existing_root" = "$root" ] ||
    die "$name already belongs to the worktree $existing_root"

  ensure_router
  docker rm -f "$name" >/dev/null 2>&1 || true
  # shellcheck source=/dev/null
  source "$module_dir/scripts/recipes/$service.sh"
  recipe_start "$name" "$url" "$root" "${docker_flags[@]}"

  local code
  for _ in $(seq 1 60); do
    code="$(curl -s -o /dev/null -w '%{http_code}' -H "Host: $host" "http://127.0.0.1:$router_port/" || true)"
    case "$code" in
    000 | 404 | 500 | 502 | 503 | 504) sleep 1 ;;
    *)
      if command -v herdr-attachments >/dev/null 2>&1; then
        herdr-attachments add "$url" --kind preview --title "$service preview" --added-by branch-preview >/dev/null 2>&1 || true
      fi
      echo "$url"
      return 0
      ;;
    esac
  done
  docker logs --tail 20 "$name" >&2
  die "preview did not answer within 60s (last status $code)"
}

down() {
  local slug service
  slug="$(branch_slug)"
  for service in ${1:-$(jq -r 'keys[]' "$module_dir/services.json")}; do
    docker rm -f "preview-$service-$slug" >/dev/null 2>&1 || true
    if command -v herdr-attachments >/dev/null 2>&1; then
      herdr-attachments remove "https://$slug.$service.$host_name.internal" >/dev/null 2>&1 || true
    fi
  done
  if [ -z "$(docker ps -aq --filter label=branch-preview.slug)" ]; then
    docker rm -f "$router_name" >/dev/null 2>&1 || true
    docker network rm "$network" >/dev/null 2>&1 || true
  fi
}

list() {
  docker ps -a --filter label=branch-preview.slug \
    --format '{{.Label "branch-preview.slug"}}.{{.Label "branch-preview.service"}}.'"$host_name"'.internal\t{{.Status}}\t{{.Label "branch-preview.worktree"}}'
}

[ $# -ge 1 ] || usage
cmd="$1"
shift
case "$cmd" in
up | down) "$cmd" "$@" ;;
list) list ;;
*) usage ;;
esac
