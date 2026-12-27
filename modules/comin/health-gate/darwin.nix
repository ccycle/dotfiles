{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.comin.healthGate;
  gate = pkgs.writeShellApplication {
    name = "comin-health-gate";
    runtimeInputs = [
      pkgs.coreutils
      pkgs.curl
      pkgs.jq
    ];
    text = ''
      ${config.services.scheduledJobs.jobs.comin-health-gate.guard}
      export HEALTH_GATE_MODE=${escapeShellArg cfg.mode}
      export SOAK_SECONDS=${toString cfg.soakSeconds}
      export PROFILE=/nix/var/nix/profiles/system
      export STATE_DIR=/var/lib/comin-health-gate
      export TEXTFILE_DIR=/var/lib/node-exporter-textfile
      export PROM_URL=http://127.0.0.1:${toString config.networking.loopbackPorts.prometheus}
      export DARWIN_REBUILD=/run/current-system/sw/bin/darwin-rebuild
      export ON_ROLLBACK_COMMAND=${
        escapeShellArg (if cfg.onRollbackCommand == null then "" else cfg.onRollbackCommand)
      }
      exec ${pkgs.bash}/bin/bash ${./gate.sh}
    '';
  };
in
{
  imports = [ ./options.nix ];

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = config.services.comin.enable;
        message = "services.comin.healthGate requires services.comin.enable: it judges the generations comin deploys.";
      }
      {
        assertion = config.services.monitoring.enable;
        message = "services.comin.healthGate requires services.monitoring.enable: it reads local Prometheus and writes node_exporter textfile metrics.";
      }
    ];

    environment.systemPackages = [ gate ];

    launchd.daemons.comin-health-gate = {
      command = "/run/current-system/sw/bin/comin-health-gate";
      serviceConfig = {
        RunAtLoad = true;
        AbandonProcessGroup = true;
        StartInterval = 60;
        StandardOutPath = "/var/log/comin-health-gate.log";
        StandardErrorPath = "/var/log/comin-health-gate.log";
      };
    };

    services.scheduledJobs.jobs.comin-health-gate.description =
      "デプロイ後の世代を Prometheus で検証し、劣化したら正常だった世代に戻す";
  };
}
