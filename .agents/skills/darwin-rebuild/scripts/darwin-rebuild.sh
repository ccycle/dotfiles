#!/bin/sh
set -eu

NIX="nix --extra-experimental-features nix-command --extra-experimental-features flakes"

repo_root="$(git -C "$(dirname -- "$0")" rev-parse --show-toplevel)"
arch="$(${NIX} eval --impure --raw --expr 'builtins.currentSystem')"

# Discover available profiles from the main flake's darwinConfigurations.
# Enumerates fully-qualified config paths (e.g. "bootstrap.aarch64-darwin",
# "mac-mini-m4") by checking whether each top-level attr is a direct
# darwinSystem (has .system) or a per-architecture attrset.
all_configs="$(${NIX} eval "${repo_root}#darwinConfigurations" --apply '
  configs:
  let
    isConfig = v: v ? system;
    resolve = name:
      let v = configs.${name};
      in if isConfig v then [ name ]
         else map (sub: "${name}.${sub}")
           (builtins.filter (sub: isConfig v.${sub}) (builtins.attrNames v));
  in builtins.concatStringsSep "\n"
    (builtins.concatMap resolve (builtins.attrNames configs))
' --raw 2>/dev/null || echo "")"

# User-facing short names (strip architecture suffix for display)
display_profiles="$(echo "${all_configs}" | sed -E 's/\.(aarch64|x86_64)-darwin$//' | sort -u)"

show_usage() {
  echo "Usage: $(basename -- "$0") [profile]"
  echo ""
  echo "Without a profile, uses this machine's LocalHostName ($(scutil --get LocalHostName 2>/dev/null || echo unknown))."
  echo ""
  echo "Profiles (from flake.nix darwinConfigurations):"
  echo "${display_profiles}" | sed 's/^/  /'
}

if [ $# -gt 1 ] || [ "${1:-}" = "--help" ] || [ "${1:-}" = "-h" ]; then
  show_usage >&2
  exit 1
fi

if [ -z "${display_profiles}" ]; then
  echo "Could not list darwinConfigurations from ${repo_root}; run: nix eval ${repo_root}#darwinConfigurations --apply builtins.attrNames" >&2
  exit 1
fi

if [ $# -eq 1 ]; then
  profile="$1"
else
  profile="$(scutil --get LocalHostName)"
fi

flake_root="${repo_root}"
app="darwin-rebuild"

if echo "${all_configs}" | grep -qx "${profile}"; then
  config="${profile}"
elif echo "${all_configs}" | grep -qx "${profile}\.${arch}"; then
  config="${profile}.${arch}"
else
  echo "Unknown profile: ${profile}" >&2
  echo "" >&2
  show_usage >&2
  exit 1
fi

if ! git -C "${repo_root}" fetch -q origin main; then
  echo "Could not fetch origin main into ${repo_root}; fix the remote or network, then rerun." >&2
  exit 1
fi
if ! git -C "${repo_root}" merge-base --is-ancestor FETCH_HEAD HEAD; then
  echo "Refusing to switch: HEAD ($(git -C "${repo_root}" rev-parse --short HEAD)) does not contain origin/main ($(git -C "${repo_root}" rev-parse --short FETCH_HEAD))." >&2
  echo "Switching would roll back what comin deployed from main. Rebase first: git -C ${repo_root} rebase origin/main" >&2
  exit 1
fi

head_in_main=0
git -C "${repo_root}" merge-base --is-ancestor HEAD FETCH_HEAD || head_in_main=$?
if [ "${head_in_main}" -gt 1 ]; then
  echo "Could not check whether HEAD is contained in origin/main (git merge-base exit ${head_in_main}); fix the repository state in ${repo_root}, then rerun." >&2
  exit 1
fi

eval sudo -H ${NIX} run "${flake_root}#${app}" -- switch --flake "${flake_root}#${config}" --impure -L

# Best-effort push of the new system and home-manager closures to the attic
# cache (push-on-event model). Failures must not fail the rebuild.
if [ "${app}" != "default" ] && command -v attic >/dev/null 2>&1; then
  system_path="$(readlink -f /run/current-system 2>/dev/null || true)"
  hm_path="$(readlink -f "${HOME}/.local/state/nix/profiles/home-manager" 2>/dev/null || true)"
  for p in ${system_path} ${hm_path}; do
    # readlink -f on macOS returns the literal path unresolved (not empty)
    # when the target doesn't exist, e.g. modern home-manager embedded as a
    # nix-darwin module no longer creates ~/.local/state/nix/profiles/home-manager
    # unless enableLegacyProfileManagement is set - so also require -e here.
    [ -n "${p}" ] && [ -e "${p}" ] || continue
    echo "Pushing ${p} to attic cache 'dotfiles'..."
    if ! attic push dotfiles "${p}" >/dev/null 2>&1; then
      echo "Warning: attic push failed for ${p}; cache not updated." >&2
      echo "Hint: If this is a new machine, ensure you have run 'attic login' and installed the Caddy CA." >&2
    fi
  done
fi

if [ "${head_in_main}" -eq 1 ]; then
  echo "Note: this generation stays only until comin deploys the next commit on main; merging this branch makes it permanent." >&2
  echo "Go back to comin's last deployment without pushing: comin deployment submit-latest" >&2
fi
