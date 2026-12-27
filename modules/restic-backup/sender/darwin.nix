{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  warnIfVolumeMissing = import ../../../utils/warnIfVolumeMissing.nix;
  vol = warnIfVolumeMissing lib "restic-backup" (config.custom.storage.volumes.restic-backup or "");
  root = config.services.resticBackup;
  cfg = root.sender;
  hostName = config.networking.hostName;
  docker = "${pkgs.docker}/bin/docker";
  stateDir = "/private/var/lib/restic-backup";
  stage = "${stateDir}/staging";
  caFile = ../../monitoring/ca + "/${cfg.receiverHost}-root.pem";
  mountReadOnly = p: ''-v "${p}:${p}:ro"'';
  forgejoDumps = "${forgejo.dataDir}/dumps";

  forgejo = config.services.forgejo;
  opencloud = config.services.opencloud;
  immich = config.services.immich;
  pocketId = config.services.pocket-id;

  dumpSteps = concatStringsSep "\n" (
    optional forgejo.enable ''
      recent_dumps=$(${docker} run --rm --entrypoint find ${mountReadOnly forgejoDumps} ${root.images.restic} \
        "${forgejoDumps}" -name 'forgejo-dump-*.zip' -mtime -2)
      [ -n "$recent_dumps" ] || fail "no Forgejo dump newer than 2 days in ${forgejoDumps}"
    ''
    ++ optional pocketId.enable ''
      ${docker} exec -i "$(compose_container pocket-id pocket-id)" /app/pocket-id export --path - > "$stage/pocket-id-export.zip"
      /usr/bin/unzip -tq "$stage/pocket-id-export.zip" >/dev/null
      ${docker} exec "$(compose_container pocket-id pocket-id)" cat /app/encryption_key > "$stage/pocket-id-encryption_key"
    ''
    ++ optional immich.enable ''
      ${docker} exec "$(compose_container immich database)" pg_dumpall --username immich --clean --if-exists \
        | /usr/bin/gzip > "$stage/immich-pg_dumpall.sql.gz"
      /usr/bin/gzip -t "$stage/immich-pg_dumpall.sql.gz"
    ''
  );

  sources =
    optional forgejo.enable forgejoDumps
    ++ optionals immich.enable [
      immich.uploadDir
      immich.photoDir
    ]
    ++ optionals opencloud.enable [
      opencloud.userFilesDir
      opencloud.dataDir
      opencloud.configDir
    ];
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
        message = "services.resticBackup.sender requires services.monitoring.enable = true: the backup job writes node_exporter textfile metrics.";
      }
      {
        assertion = !forgejo.enable || forgejo.backupEnable;
        message = "services.resticBackup.sender backs up Forgejo through dataDir/dumps; set services.forgejo.backupEnable = true.";
      }
      {
        assertion = dumpSteps != "" || sources != [ ];
        message = "services.resticBackup.sender has nothing to back up: none of forgejo, pocket-id, immich, opencloud is enabled.";
      }
    ];

    environment.etc."newsyslog.d/restic-backup.conf".text = ''
      # logfilename              [owner:group]  mode  count  size  when  flags
      /var/log/restic-backup.log                644   7      10240 *     GZ
    '';

    launchd.daemons.restic-backup = {
      serviceConfig = {
        StartCalendarInterval = [
          {
            Hour = 4;
            Minute = 30;
          }
        ];
        StandardOutPath = "/var/log/restic-backup.log";
        StandardErrorPath = "/var/log/restic-backup.log";
      };
      script = ''
        set -euo pipefail
        ${root.taskMetricsScript}
        start=$(date +%s)
        trap 'rc=$?; record_task_metrics backup ${root.textfileDir} "$start" "$rc"' EXIT
        arm_deadline backup ${root.textfileDir} "$start" 7200

        fail() {
          echo "restic-backup: $1" >&2
          exit 1
        }
        compose_container() {
          ids=$(${docker} ps -q --filter "label=com.docker.compose.project=$1" --filter "label=com.docker.compose.service=$2")
          set -- $ids
          [ "$#" -eq 1 ] || fail "expected exactly one running compose container, found: '$ids'"
          echo "$1"
        }

        stage="${stage}"
        rm -rf "$stage"
        mkdir -p "$stage" "${stateDir}/cache"
        chown ${config.system.primaryUser} "${stateDir}" "$stage" "${stateDir}/cache"
        chmod 700 "${stateDir}"
        ${dumpSteps}

        export RESTIC_REPOSITORY="rest:https://${hostName}:$(cat ${config.sops.secrets.restic_rest_password.path})@backup.${cfg.receiverHost}.internal/${hostName}/"
        RESTIC_PASSWORD=$(cat ${config.sops.secrets.restic_repository_password.path})
        export RESTIC_PASSWORD
        restic() {
          ${docker} run --rm -e RESTIC_REPOSITORY -e RESTIC_PASSWORD -e RESTIC_CACERT=/ca.pem \
            -v "${caFile}:/ca.pem:ro" -v "${stateDir}/cache:/root/.cache/restic" \
            ${mountReadOnly stage} ${concatMapStringsSep " " mountReadOnly sources} \
            ${root.images.restic} "$@"
        }

        restic cat config >/dev/null 2>&1 || restic init
        restic backup --host ${hostName} --tag restic-backup "$stage" ${
          concatMapStringsSep " " (p: ''"${p}"'') sources
        }
      '';
    };
  };
}
