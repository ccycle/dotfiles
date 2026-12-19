{ config, lib, ... }:

with lib;

let
  warnIfVolumeMissing = import ../../utils/warnIfVolumeMissing.nix;
  vol = warnIfVolumeMissing lib "monitoring" (config.custom.storage.volumes.monitoring or "");
  cfg = config.services.monitoring;
in
{
  imports = [
    ./options.nix
    ./ntfy/darwin.nix
    ./agent-blockers/darwin.nix
    ./dora-metrics/darwin.nix
  ];

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = vol != "";
        message = "custom.storage.volumes.monitoring must be set in the host module (modules/<host>/darwin.nix)";
      }
    ];

    services.monitoring.dataDir = mkDefault "${vol}/monitoring";
    services.monitoring.mountPoint = mkIf (hasPrefix "/Volumes/" vol) (mkDefault vol);

    services.monitoring.gitlabLogsDir = mkIf config.services.gitlab.enable (
      mkDefault config.services.gitlab.logsDir
    );
  };
}
