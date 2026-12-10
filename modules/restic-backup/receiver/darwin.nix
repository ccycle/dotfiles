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
  docker = "${pkgs.docker}/bin/docker";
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
        set -euo pipefail
        ${optionalString (hasPrefix "/Volumes/" vol) (waitForMount vol)}
        until [ -S /var/run/docker.sock ]; do
          echo "Waiting for OrbStack socket..."
          sleep 5
        done

        HTPASSWD=$(cat ${config.sops.secrets.restic_rest_htpasswd.path})
        export HTPASSWD
        ${docker} rm -f restic-rest-server >/dev/null 2>&1 || true
        exec ${docker} run --rm --name restic-rest-server \
          -p 127.0.0.1:${toString cfg.port}:8000 \
          -v "${repoDir}:/data" \
          -e HTPASSWD \
          --entrypoint sh ${root.images.restServer} -c \
          'printf "%s\n" "$HTPASSWD" >/tmp/htpasswd && exec rest-server --listen :8000 --path /data --append-only --private-repos --htpasswd-file /tmp/htpasswd'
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
        RESTIC_PASSWORD=$(cat ${config.sops.secrets.restic_repository_password.path})
        export RESTIC_PASSWORD
        restic() {
          ${docker} run --rm -e RESTIC_PASSWORD -v "${repoDir}/${cfg.writerUser}:/repo" \
            ${root.images.restic} --repo /repo "$@"
        }

        restic forget --prune --retry-lock 2h \
          --keep-daily ${toString cfg.keepDaily} \
          --keep-weekly ${toString cfg.keepWeekly} \
          --keep-monthly ${toString cfg.keepMonthly}
        restic check --retry-lock 2h
      '';
    };
  };
}
