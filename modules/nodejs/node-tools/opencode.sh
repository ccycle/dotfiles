case "${1-}" in
run | mini)
  subcommand=$1
  shift
  exec "$real" "$subcommand" --standalone "$@"
  ;;
"" | -*) ;;
*) [ -d "$1" ] || exec "$real" "$@" ;;
esac

args=()
model=''
standalone=(--standalone)
while [ $# -gt 0 ]; do
  case $1 in
  --model | -m)
    model=${2:?"$1 needs a provider/model value"}
    shift 2
    ;;
  --model=*)
    model=${1#*=}
    shift
    ;;
  --server | --server=*)
    standalone=()
    args+=("$1")
    shift
    ;;
  *)
    args+=("$1")
    shift
    ;;
  esac
done
if [ -n "$model" ]; then
  if [[ $model == *[\"\\]* ]]; then
    echo "opencode: --model must not contain quotes or backslashes: $model" >&2
    exit 1
  fi
  export OPENCODE_CONFIG_CONTENT="{\"model\":\"$model\"}"
fi
exec "$real" ${standalone[@]+"${standalone[@]}"} ${args[@]+"${args[@]}"}
