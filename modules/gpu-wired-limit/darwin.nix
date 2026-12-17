{ config, lib, ... }:
let
  cfg = config.custom.gpuWiredLimit;
  reservedMB = toString cfg.reservedMB;
in
{
  imports = [ ./options.nix ];

  config = lib.mkIf cfg.enable {
    launchd.daemons.gpu-wired-limit = {
      script = ''
        set -euo pipefail
        total_mb=$(( $(/usr/sbin/sysctl -n hw.memsize) / 1048576 ))
        limit_mb=$(( total_mb - ${reservedMB} ))
        if [ "$limit_mb" -le 0 ]; then
          echo "custom.gpuWiredLimit.reservedMB=${reservedMB} leaves nothing of hw.memsize=$total_mb MiB" >&2
          exit 1
        fi
        /usr/sbin/sysctl -w iogpu.wired_limit_mb="$limit_mb"
      '';
      serviceConfig = {
        RunAtLoad = true;
        StandardOutPath = "/var/log/gpu-wired-limit.log";
        StandardErrorPath = "/var/log/gpu-wired-limit.log";
      };
    };
  };
}
