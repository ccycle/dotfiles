{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.obsidianTodoAgent;
  log = "/Users/${config.system.primaryUser}/Library/Logs/obsidian-todo-agent.log";
in
{
  options.services.obsidianTodoAgent = {
    enable = mkEnableOption "daily headless dispatch of Kanban (dotfiles) Todo cards to AgentDrafts/ and plan-only herdr worktrees";

    repoDir = mkOption {
      type = types.str;
      description = "Dotfiles checkout the job runs git/herdr against (worktrees are created from it).";
    };

    model = mkOption {
      type = types.str;
      description = "Claude model (claude --model) used for slugs, drafts, and the Claude Code worker. Vault note contents are sent to Anthropic.";
    };
  };

  config = mkIf cfg.enable {
    # User agent: it needs this user's herdr socket, GUI session (to start
    # Obsidian for LiveSync), and Claude Code login.
    launchd.user.agents.obsidian-todo-agent = {
      serviceConfig = {
        StartCalendarInterval = [
          {
            Hour = 6;
            Minute = 0;
          }
        ];
        StandardOutPath = log;
        StandardErrorPath = log;
      };
      script = ''
        ${config.services.scheduledJobs.jobs.obsidian-todo-agent.guard}
        export PATH="/etc/profiles/per-user/${config.system.primaryUser}/bin:${pkgs.jq}/bin:${pkgs.curl}/bin:${pkgs.gawk}/bin:${pkgs.git}/bin:$PATH"
        export REPO_DIR=${escapeShellArg cfg.repoDir}
        export MODEL=${escapeShellArg cfg.model}
        exec ${pkgs.bash}/bin/bash ${./scan.sh}
      '';
    };

    services.scheduledJobs.jobs.obsidian-todo-agent.description =
      "Kanban (dotfiles) の Todo カードから初稿と plan-only worktree を作る";
  };
}
