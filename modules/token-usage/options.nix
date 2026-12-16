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
  quotaHeader = ./quota-header.prom;
  claudeStatusline = pkgs.writeShellApplication {
    name = "claude-statusline";
    runtimeInputs = [ pkgs.jq ];
    text = builtins.readFile ./claude-statusline.sh;
  };
in
{
  options.services.tokenUsage = {
    enable = mkEnableOption "Claude Code / opencode / agy token-usage, cost and quota aggregation into this host's node-exporter textfile dir";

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
      statusLine = {
        type = "command";
        command = "${claudeStatusline}/bin/claude-statusline ${cfg.textfileDir} ${quotaHeader}";
      };
    };

    assertions = [
      {
        assertion = config.services.monitoring.enable;
        message = "services.tokenUsage writes into the local node-exporter textfile dir, so it requires services.monitoring.enable on the same host.";
      }
    ];

    services.scheduledJobs.jobs.token-usage.description =
      "Claude Code / opencode / agy のトークン使用量、コスト、残りクォータを集計する";

    launchd.user.agents.token-usage = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 300;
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
          --out "${cfg.textfileDir}/token_usage.prom" \
          --agy /etc/profiles/per-user/${config.system.primaryUser}/bin/agy \
          --quota-header ${quotaHeader} \
          --agy-quota-out "${cfg.textfileDir}/agy_quota.prom"
      '';
    };
  };
}
