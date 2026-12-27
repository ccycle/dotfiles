{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.monitoring;
  nodeExporterTextfileDir = cfg.textfileDir;
  composeFile = ./compose.yaml;
  waitForMount = import ../../utils/waitForMount.nix;
  # Every enabled service that owns a dataDir gets one size-over-time
  # metric, labeled by service name, so "is X accumulating?" is answerable
  # for all of them from a single textfile collector instead of one
  # launchd daemon per service. Attic has no dataDir option (its storage
  # path is hardcoded in modules/attic/options.nix), so it's hardcoded
  # here too rather than invented as a new option nothing else reads.
  dataDirTargets =
    lib.optional config.services.opencloud.enable {
      name = "opencloud";
      dir = config.services.opencloud.dataDir;
    }
    ++ lib.optional config.services.forgejo.enable {
      name = "forgejo";
      dir = config.services.forgejo.dataDir;
    }
    ++ lib.optional config.services.navidrome.enable {
      name = "navidrome";
      dir = config.services.navidrome.dataDir;
    }
    ++ lib.optional config.services.gitlab.enable {
      name = "gitlab";
      dir = config.services.gitlab.dataDir;
    }
    ++ lib.optional config.services.staticReports.enable {
      name = "static-reports";
      dir = config.services.staticReports.dataDir;
    }
    ++ lib.optional config.services.atticd.enable {
      name = "attic";
      dir = "/var/lib/atticd/storage";
    }
    ++ lib.optional config.services.immich.enable {
      name = "immich-upload";
      dir = config.services.immich.uploadDir;
    }
    ++ lib.optional config.services.immich.enable {
      name = "immich-db";
      dir = config.services.immich.dbDir;
    };
  measureDirSize =
    dir:
    if lib.hasPrefix "/Volumes/" dir then
      "${pkgs.docker}/bin/docker run --rm --mount type=bind,src=${dir},dst=/data,readonly busybox:1.37.0 du -sb /data"
    else
      ''[ -d "${dir}" ] && ${pkgs.coreutils}/bin/du -sb "${dir}"'';
  prometheusConfig = ./prometheus.yml;
  scrapeFiles =
    lib.optional config.services.immich.enable ./scrape/immich.yml
    ++ lib.optional config.services.opencloud.enable ./scrape/opencloud.yml
    ++ lib.optional config.services.forgejo.enable ./scrape/forgejo.yml
    ++ lib.optional config.services.atticd.enable ./scrape/attic.yml
    ++ lib.optional config.services.comin.enable ./scrape/comin.yml
    ++ lib.optional (cfg.federate.hosts != [ ]) federateScrapeFile;
  federateCaFile = host: ./ca + "/${host}-root.pem";
  federateScrapeFile = pkgs.writeText "federate.yml" (
    builtins.toJSON {
      scrape_configs = map (host: {
        job_name = "federate-${host}";
        honor_labels = true;
        metrics_path = "/federate";
        scheme = "https";
        params."match[]" = [
          ''{__name__=~"comin_.+"}''
          ''{__name__=~"restic_task_.+"}''
          ''probe_success{job="endpoint-probe"}''
        ];
        tls_config.ca_file = "/etc/prometheus/scrape.d/${host}-root.pem";
        static_configs = [
          {
            targets = [ "prometheus.${host}.internal" ];
            labels.peer = host;
          }
        ];
      }) cfg.federate.hosts;
    }
  );
  scrapeDir = pkgs.runCommand "prometheus-scrape.d" { } ''
    mkdir $out
    ${lib.concatMapStrings (f: "cp ${f} $out/${baseNameOf f}\n") scrapeFiles}
    ${lib.concatMapStrings (
      host: "cp ${federateCaFile host} $out/${host}-root.pem\n"
    ) cfg.federate.hosts}
  '';
  probeTargets = pkgs.writeText "probe-targets.json" (
    builtins.toJSON [
      {
        targets = map (e: e.url) (builtins.filter (e: e.alwaysOn) config.services.caddy.portalEntries);
      }
    ]
  );
  blackboxConfig = ./blackbox.yml;
  prometheusRules = ./prometheus-rules.yml;
  lokiConfig = ./loki-config.yml;
  alloyConfig = ./alloy-config.alloy;
  tempoConfig = ./tempo.yml;
  alertmanagerConfig = ./alertmanager.yml;
  prometheusUrl = "https://prometheus.${config.networking.hostName}.internal";
  notifyUrlFile = pkgs.writeText "notify-url" "https://ntfy.${cfg.notify.ntfyHost}.internal/${cfg.notify.topic}?template=alertmanager&click=${prometheusUrl}/alerts";
  notifyCaFile = ./ca + "/${cfg.notify.ntfyHost}-root.pem";
  grafanaProvisioningDir = ./grafana/provisioning;
  grafanaDashboardsDir = ./grafana/dashboards;
  launchdJobStateName = "launchd-job-state";
  jobLines =
    domain: jobs:
    mapAttrsToList (
      name: job:
      "${domain} ${job.serviceConfig.Label or "org.nixos.${name}"} ${
        boolToString ((job.serviceConfig.KeepAlive or false) == true)
      }"
    ) (filterAttrs (name: _: name != launchdJobStateName) jobs);
  launchdJobList = concatStringsSep "\n" (
    jobLines "system" config.launchd.daemons ++ jobLines "user" config.launchd.user.agents
  );
in
{
  options.services.monitoring = {
    enable = mkEnableOption "Monitoring stack";

    textfileDir = mkOption {
      type = types.str;
      readOnly = true;
      default = "/var/lib/node-exporter-textfile";
      description = "Directory node-exporter's textfile collector reads; host-local writers drop .prom files here.";
    };

    notify.ntfyHost = mkOption {
      type = types.str;
      description = "Host running services.ntfy that receives every alert for a human. Its public Caddy root certificate must be committed as modules/monitoring/ca/<host>-root.pem.";
    };

    notify.topic = mkOption {
      type = types.str;
      description = "ntfy topic every alert is posted to; the herdr ntfy trigger subscribes to the same topic.";
    };

    federate.hosts = mkOption {
      type = types.listOf types.str;
      description = "Peer hosts whose Prometheus this host federates over https://prometheus.<host>.internal, so a peer stuck on a broken generation alerts here. Each peer's public Caddy root certificate must be committed as modules/monitoring/ca/<host>-root.pem.";
    };

    prometheusAuthHash = mkOption {
      type = types.str;
      default = "";
      description = ''
        bcrypt hash for Prometheus basic auth. Generate with:
        nix run nixpkgs#caddy -- hash-password --plaintext <PASSWORD>
        Set to empty string to disable auth.
      '';
    };

    dataDir = mkOption {
      type = types.str;
      default = "/var/lib/monitoring";
      description = "Base directory for Prometheus and Loki data storage on the host.";
    };

    grafanaDataVolume = mkOption {
      type = types.str;
      default = "grafana-data";
      description = "Docker named volume holding Grafana's SQLite database and plugins. A named volume lives on VM-internal storage (not virtiofs), which is what SQLite requires; see design.md.";
    };

    gitlabLogsDir = mkOption {
      type = types.str;
      default = "";
      description = "GitLab host log directory to collect into Loki. Empty disables collection.";
    };

    mountPoint = mkOption {
      type = types.str;
      default = "";
      description = "If set, wait for this volume to be mounted before starting (e.g. /Volumes/<YOUR_DRIVE>).";
    };
  };

  config = mkIf cfg.enable {
    services.caddy.portalEntries = [
      {
        name = "Grafana";
        url = "https://grafana.${config.networking.hostName}.internal";
        descriptionJa = "ダッシュボード＆可視化";
        descriptionEn = "Dashboards & Visualization";
        logoSvg = builtins.readFile ./grafana-logo.svg;
        alwaysOn = true;
      }
      {
        name = "Prometheus";
        url = "https://prometheus.${config.networking.hostName}.internal";
        descriptionJa = "モニタリングシステム";
        descriptionEn = "Monitoring System";
        logoSvg = builtins.readFile ./prometheus-logo.svg;
        alwaysOn = true;
      }
    ];

    environment.etc."newsyslog.d/monitoring.conf".text = ''
      # logfilename          [owner:group]  mode  count  size  when  flags
      /var/log/monitoring.log                644   7      10240 *     GZ
      /var/log/cpu-snapshot.log              644   7      10240 *     GZ
    '';

    networking.loopbackPorts = {
      grafana = 3200;
      prometheus = 9090;
      blackbox-exporter = 9115;
      node-exporter = 9100;
    };

    environment.etc."caddy/sites/grafana.caddy".text = ''
      https://grafana.${config.networking.hostName}.internal {
        import internal_tls
        reverse_proxy 127.0.0.1:3200
      }
    '';

    environment.etc."caddy/sites/prometheus.caddy".text = ''
      https://prometheus.${config.networking.hostName}.internal {
        import internal_tls
        ${lib.optionalString (
          cfg.prometheusAuthHash != ""
        ) "basicauth / prometheus ${cfg.prometheusAuthHash}"}
        reverse_proxy 127.0.0.1:9090
      }
    '';

    # Confidential OIDC client registered on Pocket ID. The client secret is
    # captured by .agents/skills/pocket-id-register-clients/scripts/pocket-id-register-clients.sh; the client ID is
    # fixed (plaintext) and matches GRAFANA_OIDC_CLIENT_ID below.
    services.pocket-id.oidcClients = [
      {
        name = "Grafana";
        clientId = "grafana";
        isPublic = false;
        pkceEnabled = false;
        callbackURLs = [ "https://grafana.${config.networking.hostName}.internal/login/generic_oauth" ];
        logoutCallbackURLs = [
          "https://grafana.${config.networking.hostName}.internal/login/generic_oauth"
        ];
        secretFile = "modules/monitoring/secrets-${config.networking.hostName}.yaml";
        secretKey = "grafana_oidc_client_secret";
        allowedGroups = [ "grafana_admins" ];
      }
    ];

    # Pocket ID group for Grafana access control. Only members of this
    # group can log in to Grafana via OIDC (enforced by allowedGroups
    # on the client above).
    services.pocket-id.oidcGroups = [
      {
        name = "grafana_admins";
        friendlyName = "Grafana Admins";
      }
    ];

    sops.secrets.grafana_admin_password = {
      sopsFile = ./secrets-${config.networking.hostName}.yaml;
    };
    sops.secrets.grafana_oidc_client_secret = {
      sopsFile = ./secrets-${config.networking.hostName}.yaml;
    };

    # CLI query tools for log/metrics investigation (see the
    # investigate-service skill): logcli from grafana-loki, promtool
    # from prometheus.
    environment.systemPackages = [
      pkgs.grafana-loki
      pkgs.prometheus
    ];

    # Host-level (macOS) metrics: node_exporter runs as a native launchd
    # daemon (loopback-only on 9100), NOT inside the Docker stack — a Linux
    # container via OrbStack would only observe the container/VM's own
    # filesystem, not the true host APFS volumes. Same pattern as atticd.
    launchd.daemons.blackbox-exporter = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/log/blackbox-exporter.log";
        StandardErrorPath = "/var/log/blackbox-exporter.log";
      };
      script = ''
        exec ${pkgs.prometheus-blackbox-exporter}/bin/blackbox_exporter \
          --web.listen-address=127.0.0.1:9115 \
          --config.file=${blackboxConfig}
      '';
    };

    launchd.daemons.node-exporter = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/log/node-exporter.log";
        StandardErrorPath = "/var/log/node-exporter.log";
      };
      script = ''
        mkdir -p ${nodeExporterTextfileDir}
        # World-writable (same trust model as $MONITORING_DATA_DIR below):
        # modules/token-usage writes its .prom file in here as the
        # regular user, not root, on a single-user trusted home server.
        chmod 777 ${nodeExporterTextfileDir}
        ${lib.optionalString (
          dataDirTargets == [ ]
        ) "rm -f ${nodeExporterTextfileDir}/data_dir_size_bytes.prom"}
        exec ${pkgs.prometheus-node-exporter}/bin/node_exporter \
          --web.listen-address=127.0.0.1:9100 \
          --collector.textfile.directory=${nodeExporterTextfileDir}
      '';
    };

    # Per-service dataDir size metric (the question is "is this service's
    # data accumulating over time?"), which the whole-volume
    # node_filesystem_* metrics cannot answer directly. Runs regularly,
    # writing one .prom file into node_exporter's textfile dir, one line per
    # entry in dataDirTargets, for the next scrape to pick up.
    launchd.daemons.data-dir-size = lib.mkIf (dataDirTargets != [ ]) {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 300;
        StandardOutPath = "/var/log/data-dir-size.log";
        StandardErrorPath = "/var/log/data-dir-size.log";
      };
      script = ''
        OUT="${nodeExporterTextfileDir}"
        mkdir -p "$OUT"
        {
          echo "# HELP data_dir_size_bytes Size of a service's dataDir in bytes."
          echo "# TYPE data_dir_size_bytes gauge"
          ${lib.concatMapStringsSep "\n" (t: ''
            if DU=$(${measureDirSize t.dir}); then
              echo "data_dir_size_bytes{service=\"${t.name}\"} $(echo "$DU" | ${pkgs.coreutils}/bin/cut -f1)"
            fi
          '') dataDirTargets}
        } > "$OUT/data_dir_size_bytes.prom".tmp
        ${pkgs.coreutils}/bin/mv "$OUT/data_dir_size_bytes.prom".tmp "$OUT/data_dir_size_bytes.prom"
      '';
    };

    # Thermal pressure (root daemon: powermetrics requires root). Apple
    # Silicon exposes no numeric die-temperature sampler in this macOS
    # version's powermetrics (`--samplers smc` doesn't exist; verified live
    # on mac-mini-m4-pro, macOS 26.5.2) — only a categorical pressure level
    # via `--samplers thermal` ("Current pressure level: Nominal"), so that
    # categorical level is encoded numerically instead of a Celsius reading.
    launchd.daemons.thermal-pressure = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 300;
        StandardOutPath = "/var/log/thermal-pressure.log";
        StandardErrorPath = "/var/log/thermal-pressure.log";
      };
      script = ''
        OUT="${nodeExporterTextfileDir}"
        mkdir -p "$OUT"
        LEVEL=$(/usr/bin/powermetrics -i1000 -n1 --samplers thermal 2>/dev/null \
          | ${pkgs.gnugrep}/bin/grep "Current pressure level" \
          | ${pkgs.gnused}/bin/sed 's/.*: *//')
        case "$LEVEL" in
          Nominal) VALUE=0 ;;
          Moderate) VALUE=1 ;;
          Heavy) VALUE=2 ;;
          Trapping) VALUE=3 ;;
          Sleeping) VALUE=4 ;;
          *) VALUE=-1 ;;
        esac
        cat > "$OUT/thermal_pressure_level.prom".tmp <<EOF
        # HELP thermal_pressure_level macOS thermal pressure level (0=Nominal,1=Moderate,2=Heavy,3=Trapping,4=Sleeping,-1=unknown).
        # TYPE thermal_pressure_level gauge
        thermal_pressure_level $VALUE
        EOF
        ${pkgs.coreutils}/bin/mv "$OUT/thermal_pressure_level.prom".tmp "$OUT/thermal_pressure_level.prom"
      '';
    };

    launchd.daemons.cpu-snapshot = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 300;
        StandardOutPath = "/var/log/cpu-snapshot.log";
        StandardErrorPath = "/var/log/cpu-snapshot.log";
      };
      script = ''
        /bin/date -u +%FT%TZ
        /bin/ps -Awwo pid,ppid,pcpu,time,user,comm -r | /usr/bin/head -n 20
      '';
    };

    launchd.daemons.${launchdJobStateName} = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 60;
        StandardOutPath = "/var/log/launchd-job-state.log";
        StandardErrorPath = "/var/log/launchd-job-state.log";
      };
      script = ''
        set -euo pipefail
        OUT="${nodeExporterTextfileDir}"
        SYSTEM_JOBS=$(/bin/launchctl list)
        USER_JOBS=$(/bin/launchctl asuser "$(/usr/bin/id -u ${config.system.primaryUser})" /bin/launchctl list)
        {
          echo "# HELP launchd_job_loaded Whether a launchd job this repo defines is loaded (1) or missing (0)."
          echo "# TYPE launchd_job_loaded gauge"
          echo "# HELP launchd_job_running Whether the job currently has a PID."
          echo "# TYPE launchd_job_running gauge"
          echo "# HELP launchd_job_last_exit_status Last exit status launchd recorded (negative = killed by that signal)."
          echo "# TYPE launchd_job_last_exit_status gauge"
          while read -r domain label keepalive; do
            if [ "$domain" = system ]; then jobs="$SYSTEM_JOBS"; else jobs="$USER_JOBS"; fi
            row=$(printf '%s\n' "$jobs" | /usr/bin/awk -v l="$label" '$3 == l { print $1, $2 }')
            labels="domain=\"$domain\",label=\"$label\",keepalive=\"$keepalive\""
            if [ -z "$row" ]; then
              echo "launchd_job_loaded{$labels} 0"
              continue
            fi
            read -r pid status <<<"$row"
            echo "launchd_job_loaded{$labels} 1"
            if [ "$pid" = "-" ]; then echo "launchd_job_running{$labels} 0"; else echo "launchd_job_running{$labels} 1"; fi
            echo "launchd_job_last_exit_status{$labels} $status"
          done <<'JOBS'
        ${launchdJobList}
        JOBS
        } > "$OUT/launchd_job_state.prom".tmp
        ${pkgs.coreutils}/bin/mv "$OUT/launchd_job_state.prom".tmp "$OUT/launchd_job_state.prom"
      '';
    };

    launchd.daemons.monitoring-compose = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/log/monitoring.log";
        StandardErrorPath = "/var/log/monitoring.log";
      };
      script = ''
        ${optionalString (cfg.mountPoint != "") (waitForMount cfg.mountPoint)}

        until ${pkgs.docker}/bin/docker info >/dev/null 2>&1; do
          echo "Waiting for Docker to be ready..."
          sleep 5
        done

        export GRAFANA_ADMIN_PASSWORD=$(cat ${config.sops.secrets.grafana_admin_password.path})
        export GRAFANA_OIDC_CLIENT_ID="grafana"
        export GRAFANA_OIDC_CLIENT_SECRET=$(cat ${config.sops.secrets.grafana_oidc_client_secret.path})
        export GRAFANA_OIDC_ISSUER="https://auth.${config.networking.hostName}.internal"
        export MONITORING_DATA_DIR="${cfg.dataDir}"
        export PROMETHEUS_EXTERNAL_URL="${prometheusUrl}"
        export PROMETHEUS_CONFIG="${prometheusConfig}"
        export PROMETHEUS_RULES="${prometheusRules}"
        export PROMETHEUS_SCRAPE_DIR="${scrapeDir}"
        export PROBE_TARGETS="${probeTargets}"
        export LOKI_CONFIG="${lokiConfig}"
        export ALLOY_CONFIG="${alloyConfig}"
        export TEMPO_CONFIG="${tempoConfig}"
        export ALERTMANAGER_CONFIG="${alertmanagerConfig}"
        export NOTIFY_URL_FILE="${notifyUrlFile}"
        export NOTIFY_CA_FILE="${notifyCaFile}"
        export GRAFANA_PROVISIONING_DIR="${grafanaProvisioningDir}"
        export GRAFANA_DASHBOARDS_DIR="${grafanaDashboardsDir}"
        export GRAFANA_ROOT_URL="https://grafana.${config.networking.hostName}.internal"
        export GITLAB_LOGS_DIR="${cfg.gitlabLogsDir}"

        # --abort-on-container-exit: see modules/forgejo/options.nix for why
        # self-healing on crash must go through this launchd restart path
        # rather than compose.yaml's `restart:` (removed there for
        # prometheus/loki on purpose; grafana/alloy/cadvisor keep theirs
        # since they don't touch the external volume and aren't part of
        # the race, but a crash in any of them now restarts the whole
        # stack too -- an acceptable trade for a single, uniform recovery
        # path).
        exec ${pkgs.docker-compose}/bin/docker-compose \
          -f ${composeFile} \
          up --no-build --force-recreate --abort-on-container-exit
      '';
    };
  };
}
