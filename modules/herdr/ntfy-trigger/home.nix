{
  config,
  herdrPackage,
  lib,
  osConfig,
  pkgs,
  ...
}:

let
  cfg = config.custom.herdr.ntfyTrigger;
  handler = pkgs.writeShellApplication {
    name = "herdr-ntfy-trigger-handler";
    runtimeInputs = [
      herdrPackage
      pkgs.coreutils
      pkgs.findutils
      pkgs.git
      pkgs.gnused
      pkgs.jq
    ];
    text = builtins.readFile ./handler.sh;
  };
in
{
  imports = [ ./options.nix ];

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = lib.hasSuffix ".internal" (lib.removePrefix "https://" cfg.serverUrl);
        message = "custom.herdr.ntfyTrigger.serverUrl must be a tailnet https://<name>.internal URL";
      }
    ];

    launchd.agents.herdr-ntfy-trigger = {
      enable = true;
      config = {
        ProgramArguments = [
          "${pkgs.ntfy-sh}/bin/ntfy"
          "subscribe"
          "${cfg.serverUrl}/${cfg.topic}"
          "${handler}/bin/herdr-ntfy-trigger-handler"
        ];
        EnvironmentVariables = {
          HERDR_ENV = "1";
          DISABLED_FLAG = osConfig.services.scheduledJobs.jobs.herdr-ntfy-trigger.disabledFlag;
          EXPECTED_TOPIC = cfg.topic;
          DISPATCH = "${config.home.homeDirectory}/.claude/skills/herdr-worktree/scripts/dispatch.sh";
          REPO_DIR = config.custom.dotfiles.dir;
          STATE_DIR = "${config.home.homeDirectory}/.local/state/herdr-ntfy-trigger";
          LOCAL_HOST = cfg.localHost;
          PEER_HOSTS = lib.concatStringsSep " " cfg.peerHosts;
          DEDUPE_SECONDS = toString cfg.dedupeSeconds;
          PROMPT_TEMPLATE = "${./prompt.md}";
        };
        RunAtLoad = true;
        KeepAlive = true;
        StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/herdr-ntfy-trigger.log";
      };
    };
  };
}
