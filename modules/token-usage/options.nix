{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.tokenUsage;
  pricesFile = ./prices.json;
  aggregateScript = ./aggregate.py;
in
{
  options.services.tokenUsage = {
    enable = mkEnableOption "Daily Claude Code / opencode token-usage & cost aggregation into this host's node-exporter textfile dir";

    textfileDir = mkOption {
      type = types.str;
      default = "/var/lib/node-exporter-textfile";
      description = "node-exporter textfile collector directory on this host (see modules/monitoring/options.nix's nodeExporterTextfileDir).";
    };

    claudeSettings = mkOption {
      type = types.attrs;
      readOnly = true;
      description = "Claude Code settings fragment that modules/claude merges into its --settings file on hosts with this module enabled.";
    };
  };

  config = mkIf cfg.enable {
    services.tokenUsage.claudeSettings = {
      env = {
        CLAUDE_CODE_ENABLE_TELEMETRY = "1";
        OTEL_METRICS_EXPORTER = "otlp";
        OTEL_EXPORTER_OTLP_METRICS_PROTOCOL = "http/protobuf";
        OTEL_EXPORTER_OTLP_METRICS_ENDPOINT = "http://127.0.0.1:9090/api/v1/otlp/v1/metrics";
        OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE = "cumulative";
      };
    };

    assertions = [
      {
        assertion = config.services.monitoring.enable;
        message = "services.tokenUsage writes into the local node-exporter textfile dir, so it requires services.monitoring.enable on the same host.";
      }
    ];

    services.scheduledJobs.jobs.token-usage.description = "Claude Code / opencode のトークン使用量とコストを集計する";

    launchd.user.agents.token-usage = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 86400;
        StandardOutPath = "/var/tmp/token-usage.log";
        StandardErrorPath = "/var/tmp/token-usage.log";
      };
      script = ''
        ${config.services.scheduledJobs.jobs.token-usage.guard}
        set -euo pipefail
        ${pkgs.python3}/bin/python3 ${aggregateScript} \
          --prices ${pricesFile} \
          --claude-projects-dir "$HOME/.claude/projects" \
          --opencode-db "$HOME/.local/share/opencode/opencode.db" \
          --out "${cfg.textfileDir}/token_usage.prom"
      '';
    };
  };
}
