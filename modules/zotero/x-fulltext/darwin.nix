{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.zoteroXFulltext;
  user = config.system.primaryUser;
  stateFile = "/Users/${user}/.local/state/zotero-x-fulltext/library-version";
in
{
  options.services.zoteroXFulltext.enable = lib.mkEnableOption "the job that attaches the full text of X posts saved to Zotero as a tagged child note, through the Zotero Web API and fxtwitter";

  config = lib.mkIf cfg.enable {
    sops.secrets.zotero_api_key = {
      sopsFile = ./secrets-${config.networking.hostName}.yaml;
      owner = user;
    };

    services.scheduledJobs.jobs.zotero-x-fulltext.description = "Zotero に保存した X の投稿に全文ノートを付ける";

    launchd.user.agents.zotero-x-fulltext = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 1800;
        StandardOutPath = "/var/tmp/zotero-x-fulltext.log";
        StandardErrorPath = "/var/tmp/zotero-x-fulltext.log";
      };
      script = ''
        ${config.services.scheduledJobs.jobs.zotero-x-fulltext.guard}
        exec ${pkgs.python3}/bin/python3 -I ${./sync.py} ${config.sops.secrets.zotero_api_key.path} ${stateFile}
      '';
    };
  };
}
