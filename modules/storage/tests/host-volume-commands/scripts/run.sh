#!/usr/bin/env bash
set -euo pipefail

SUITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(git -C "$SUITE_DIR" rev-parse --show-toplevel)"
export REPO_ROOT

failures=$(nix eval --impure --json --expr "$(
  cat <<'NIX'
let
  root = builtins.getEnv "REPO_ROOT";
  lib = (builtins.getFlake "git+file://${root}").inputs.nixpkgs.lib;
  scan = import "${root}/utils/hostVolumeCommands.nix" lib;
  cases = {
    hostMkdir = {
      script = ''
        mkdir -p "/Volumes/X/repos"
      '';
      expected = [ ''mkdir -p "/Volumes/X/repos"'' ];
    };
    taintedVariable = {
      script = ''
        export DATA_DIR="/Volumes/X/data"
        cp /etc/a "$DATA_DIR/a"
        exec /nix/store/abc-docker-compose/bin/docker-compose up
      '';
      expected = [ ''cp /etc/a "$DATA_DIR/a"'' ];
    };
    exportWithoutDocker = {
      script = ''
        export RESTIC_REPOSITORY="/Volumes/X/repo"
        $restic check
      '';
      expected = [ ''export RESTIC_REPOSITORY="/Volumes/X/repo"'' ];
    };
    hostCommandChainedWithDocker = {
      script = ''
        mkdir -p /Volumes/X/a && /nix/store/abc-docker/bin/docker run -v /Volumes/X/a:/a img
      '';
      expected = [ "mkdir -p /Volumes/X/a && /nix/store/abc-docker/bin/docker run -v /Volumes/X/a:/a img" ];
    };
    containerOnly = {
      script = ''
        until /sbin/mount | /usr/bin/grep -q " on /Volumes/X ("; do
          echo "Waiting for volume /Volumes/X to be mounted..."
          sleep 10
        done
        fail() {
          echo "x: $1" >&2
          exit 1
        }
        restic() {
          /nix/store/abc-docker/bin/docker run --rm \
            -v "/Volumes/X/dumps:/Volumes/X/dumps:ro" img "$@"
        }
        found=$(/nix/store/abc-docker/bin/docker run --rm -v "/Volumes/X/d:/d" img find /d)
        [ -n "$found" ] || fail "nothing in /Volumes/X/d"
        restic backup "/Volumes/X/dumps"
        export DATA_DIR="/Volumes/X/data"
        exec /nix/store/abc-docker-compose/bin/docker-compose up
      '';
      expected = [ ];
    };
  };
  failures = lib.filterAttrs (_: c: c.actual != c.expected) (
    lib.mapAttrs (_: c: c // { actual = scan c.script; }) cases
  );
in
lib.mapAttrs (_: c: { inherit (c) expected actual; }) failures
NIX
)")

if [ "$failures" != "{}" ]; then
  echo "utils/hostVolumeCommands.nix returned unexpected commands:" >&2
  echo "$failures" >&2
  exit 1
fi
echo "host-volume-commands: all cases pass"
