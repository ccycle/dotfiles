#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(git -C "$(dirname "${BASH_SOURCE[0]}")" rev-parse --show-toplevel)"
cd "${REPO_ROOT}"
source "${REPO_ROOT}/.agents/skills/credentials-manager/scripts/secret-common.sh"

SOPS_WITH_RBW="${REPO_ROOT}/.agents/skills/credentials-manager/scripts/sops-with-rbw"
CHECK_RECIPIENTS="${REPO_ROOT}/.agents/skills/credentials-manager/scripts/check-recipients.sh"

usage() {
  cat <<EOF
Usage: $(basename -- "$0") --key <key> [--message <msg>] [--allow-dirty] <path/to/secrets.yaml>

Remove one key from a sops-encrypted YAML file, format the file the way CI
expects, check it still decrypts, and commit only that file. No value is ever
printed. Does not rebuild: remove the key's consumers first.

  -k, --key <key>        Dot-separated key path to remove (e.g. tailscale_api_key).
  -m, --message <msg>    Commit subject (default: "remove(secrets): <file> key=<key>").
      --allow-dirty      Permit unrelated uncommitted changes (only the target file is staged).
  -h, --help             Show this help.
EOF
}

message=""
allow_dirty=0
key=""
file=""

while [ $# -gt 0 ]; do
  case "$1" in
  -k | --key)
    [ $# -ge 2 ] || die "--key requires a value"
    key="$2"
    shift 2
    ;;
  -m | --message)
    [ $# -ge 2 ] || die "--message requires a value"
    message="$2"
    shift 2
    ;;
  --allow-dirty)
    allow_dirty=1
    shift
    ;;
  -h | --help)
    usage
    exit 0
    ;;
  -*)
    die "unknown option: $1"
    ;;
  *)
    file="$1"
    shift
    ;;
  esac
done

[ -n "${file}" ] || {
  usage >&2
  exit 1
}
[ -n "${key}" ] || die "--key is required"
[ -f "${file}" ] || die "secrets file not found: ${file}"
command -v sops >/dev/null 2>&1 || die "sops is not installed or not on PATH"

index="$(key_index "${key}")"

require_clean_tree_unless "${allow_dirty}"

echo "==> Pre-change recipient check: ${file}"
"${CHECK_RECIPIENTS}" >/dev/null ||
  die "recipient check failed before the change; fix key rules first (see modules/sops/age-keys.nix)"

before_hash="$(git hash-object -- "${file}")"

echo "==> Removing '${key}' from ${file}"
"${SOPS_WITH_RBW}" unset "${file}" "${index}"

nix fmt "${file}" >/dev/null || die "nix fmt failed on ${file}; NOT committing, because CI rejects unformatted secrets files"

after_hash="$(git hash-object -- "${file}")"
[ "${before_hash}" != "${after_hash}" ] || die "${file} did not change; not committing"

"${SOPS_WITH_RBW}" decrypt "${file}" >/dev/null ||
  die "${file} no longer decrypts after the removal; NOT committing. Inspect 'git diff ${file}' and revert if needed."
if "${SOPS_WITH_RBW}" decrypt --extract "${index}" "${file}" >/dev/null 2>&1; then
  die "'${key}' is still present in ${file}; NOT committing"
fi

echo "==> Post-change recipient check (all secrets files)..."
"${CHECK_RECIPIENTS}" ||
  die "the change broke recipient rules; NOT committing. Inspect 'git diff ${file}' and revert if needed."

echo "==> Change summary (metadata only):"
git diff --stat -- "${file}"

[ -n "${message}" ] || message="remove(secrets): ${file} key=${key}"
git add -- "${file}"
git commit -m "${message}"
echo "==> Committed: ${message}"
