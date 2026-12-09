{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  warnIfVolumeMissing = import ../../../utils/warnIfVolumeMissing.nix;
  waitForMount = import ../../../utils/waitForMount.nix;
  vol = warnIfVolumeMissing lib "restic-backup" (config.custom.storage.volumes.restic-backup or "");
  root = config.services.resticBackup;
  cfg = root.receiver;
  domain = "${config.networking.hostName}.internal";
  repoDir = "${vol}/restic-backup/repos";
in
{
  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = vol != "";
        message = "custom.storage.volumes.restic-backup must be set in the host module (modules/<host>/darwin.nix)";
      }
      {
        assertion = config.services.monitoring.enable;
        message = "services.resticBackup.receiver requires services.monitoring.enable = true: the prune job writes node_exporter textfile metrics.";
      }
    ];

    networking.loopbackPorts.restic-rest-server = cfg.port;

    environment.etc."newsyslog.d/restic-receiver.conf".text = ''
      # logfilename                  [owner:group]  mode  count  size  when  flags
      /var/log/restic-rest-server.log                644   7      10240 *     GZ
      /var/log/restic-prune.log                      644   7      10240 *     GZ
    '';

    environment.etc."caddy/sites/restic-backup.caddy".text = ''
      https://backup.${domain} {
        import internal_tls
        reverse_proxy 127.0.0.1:${toString cfg.port}
      }
    '';

    launchd.daemons.restic-rest-server = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/log/restic-rest-server.log";
        StandardErrorPath = "/var/log/restic-rest-server.log";
      };
      script = ''
        ${optionalString (hasPrefix "/Volumes/" vol) (waitForMount vol)}
        mkdir -p "${repoDir}"
        exec ${pkgs.restic-rest-server}/bin/rest-server \
          --listen 127.0.0.1:${toString cfg.port} \
          --path "${repoDir}" \
          --append-only \
          --private-repos \
          --htpasswd-file ${config.sops.secrets.restic_rest_htpasswd.path}
      '';
    };

    launchd.daemons.restic-prune = {
      serviceConfig = {
        StartCalendarInterval = [
          {
            Weekday = 0;
            Hour = 6;
            Minute = 0;
          }
        ];
        StandardOutPath = "/var/log/restic-prune.log";
        StandardErrorPath = "/var/log/restic-prune.log";
      };
      script = ''
        set -euo pipefail
        ${root.taskMetricsScript}
        start=$(date +%s)
        trap 'rc=$?; record_task_metrics prune ${root.textfileDir} "$start" "$rc"' EXIT

        ${optionalString (hasPrefix "/Volumes/" vol) (waitForMount vol)}
        export RESTIC_REPOSITORY="${repoDir}/${cfg.writerUser}"
        export RESTIC_PASSWORD_FILE=${config.sops.secrets.restic_repository_password.path}
        restic=${pkgs.restic}/bin/restic

        $restic forget --prune --retry-lock 2h \
          --keep-daily ${toString cfg.keepDaily} \
          --keep-weekly ${toString cfg.keepWeekly} \
          --keep-monthly ${toString cfg.keepMonthly}
        $restic check --retry-lock 2h
      '';
    };
  };
}
