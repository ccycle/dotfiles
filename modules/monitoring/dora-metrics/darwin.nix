{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.monitoring.doraMetrics;
  user = config.system.primaryUser;
  clone = "/Users/${user}/Library/Caches/dora-metrics/dotfiles.git";
  forgejoHost = "mac-mini-m4-pro";
  git = "${pkgs.git}/bin/git -c http.sslCAInfo=${../ca/${forgejoHost}-root.pem}";
in
{
  options.services.monitoring.doraMetrics.enable =
    lib.mkEnableOption "the PR-based DORA collector: lead time, rework rate, and the fix-follows-change failure rate from Forgejo and git, as node-exporter textfile metrics";

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = config.services.monitoring.enable;
        message = "services.monitoring.doraMetrics writes into the local node-exporter textfile dir, so it requires services.monitoring.enable on the same host.";
      }
    ];

    services.scheduledJobs.jobs.dora-metrics.description = "マージ済み PR からリードタイム・手戻り率・変更失敗率を集計する";

    launchd.user.agents.dora-metrics = {
      path = [ pkgs.git ];
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 3600;
        StandardOutPath = "/var/tmp/dora-metrics.log";
        StandardErrorPath = "/var/tmp/dora-metrics.log";
      };
      script = ''
        ${config.services.scheduledJobs.jobs.dora-metrics.guard}
        set -euo pipefail
        attempt=1
        until { [ -d ${clone} ] || ${git} clone --quiet --bare --filter=blob:none \
            https://forgejo.${forgejoHost}.internal/ccycle/dotfiles.git ${clone}; } \
          && ${git} -C ${clone} fetch --quiet origin '+refs/heads/main:refs/heads/main'
        do
          [ "$attempt" -lt 11 ] || exit 1
          attempt=$((attempt + 1))
          sleep 30
        done
        cd ${clone}
        ${pkgs.python3}/bin/python3 ${../../../.agents/skills/dora-metrics/scripts/measure.py} prometheus \
          --out "${config.services.monitoring.textfileDir}/dora_pr.prom"
      '';
    };
  };
}
