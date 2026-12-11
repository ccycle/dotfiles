die() {
  echo "secret-hash-check: $1" >&2
  exit 2
}

if [ "$#" -ne 4 ] || [ -z "$1" ]; then
  die "usage: secret-hash-check <sops-secret-name> <compose-project> <compose-service> <in-container-path>"
fi
secret_name=$1
project=$2
service=$3
container_path=$4

if [ -z "${secret_paths[$secret_name]+set}" ]; then
  die "unknown sops secret '$secret_name'; known secrets: ${!secret_paths[*]}"
fi

export DOCKER_HOST=unix:///var/run/docker.sock
container_ids=$(docker ps -q \
  --filter "label=com.docker.compose.project=$project" \
  --filter "label=com.docker.compose.service=$service")
if [ -z "$container_ids" ]; then
  die "no running container for compose project '$project' service '$service'"
fi
if [ "$(wc -l <<<"$container_ids")" -ne 1 ]; then
  die "more than one running container for compose project '$project' service '$service'"
fi

if ! secret_sum=$(sha256sum <"${secret_paths[$secret_name]}"); then
  die "cannot read sops secret '$secret_name'"
fi
if ! container_sum=$(docker exec "$container_ids" sha256sum -- "$container_path"); then
  die "cannot hash '$container_path' in $project/$service"
fi

if [ "${secret_sum%% *}" = "${container_sum%% *}" ]; then
  echo match
else
  echo mismatch
  exit 1
fi
