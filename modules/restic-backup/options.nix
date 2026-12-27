{ lib, ... }:

{
  options.services.resticBackup = {
    taskMetricsScript = lib.mkOption {
      type = lib.types.str;
      readOnly = true;
      default = builtins.readFile ./task-metrics.sh;
      description = "Shell functions record_task_metrics and arm_deadline, plus signal traps that make a killed run exit non-zero, sourced by the sender and prune jobs.";
    };

    images = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      readOnly = true;
      default = lib.importJSON ./images.json;
      description = "Container images that run restic and rest-server in OrbStack, where macOS TCC does not block access to external volumes.";
    };

    textfileDir = lib.mkOption {
      type = lib.types.str;
      readOnly = true;
      default = "/var/lib/node-exporter-textfile";
      description = "node_exporter textfile directory; keep equal to modules/monitoring/options.nix.";
    };

    receiver = {
      enable = lib.mkEnableOption "the append-only restic REST server behind Caddy at https://backup.<hostname>.internal";

      writerUser = lib.mkOption {
        type = lib.types.str;
        description = "HTTP basic-auth user of the sender, equal to the sender's networking.hostName. With --private-repos it owns the repository at <repoDir>/<writerUser>.";
      };

      port = lib.mkOption {
        type = lib.types.port;
        default = 8790;
        description = "Loopback port of rest-server.";
      };

      keepDaily = lib.mkOption {
        type = lib.types.ints.positive;
        default = 7;
      };
      keepWeekly = lib.mkOption {
        type = lib.types.ints.positive;
        default = 4;
      };
      keepMonthly = lib.mkOption {
        type = lib.types.ints.positive;
        default = 6;
      };
    };

    sender = {
      enable = lib.mkEnableOption "the daily consistent-dump restic backup to the receiver";

      receiverHost = lib.mkOption {
        type = lib.types.str;
        description = "Host running services.resticBackup.receiver. Its public Caddy root certificate must be committed as modules/monitoring/ca/<host>-root.pem.";
      };
    };
  };
}
