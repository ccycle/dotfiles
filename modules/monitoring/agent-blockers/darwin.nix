{
  config,
  lib,
  pkgs,
  herdrPackage,
  ...
}:

let
  cfg = config.services.monitoring.agentBlockers;
  user = config.system.primaryUser;
  home = "/Users/${user}";
in
{
  options.services.monitoring.agentBlockers.enable =
    lib.mkEnableOption "the agent blocker collector: herdr agent states and permission ask/deny counts as node-exporter textfile metrics";

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = config.services.monitoring.enable;
        message = "services.monitoring.agentBlockers writes into the local node-exporter textfile dir, so it requires services.monitoring.enable on the same host.";
      }
    ];

    services.scheduledJobs.jobs.agent-blockers.description = "エージェントの承認待ち・拒否の件数と herdr のエージェント状態を集計する";

    launchd.user.agents.agent-blockers = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 60;
        StandardOutPath = "/var/tmp/agent-blockers.log";
        StandardErrorPath = "/var/tmp/agent-blockers.log";
      };
      script = ''
        ${config.services.scheduledJobs.jobs.agent-blockers.guard}
        set -euo pipefail
        ${pkgs.python3}/bin/python3 ${./collect.py} \
          --herdr ${herdrPackage}/bin/herdr \
          --claude-projects-dir ${home}/.claude/projects \
          --antigravity-brain-dir ${home}/.gemini/antigravity-cli/brain \
          --out "${config.services.monitoring.textfileDir}/agent_blockers.prom"
      '';
    };
  };
}
