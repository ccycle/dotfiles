{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.zoteroTwitterFulltext;
  user = config.system.primaryUser;
  stateFile = "/Users/${user}/.local/state/zotero-twitter-fulltext/library-version";
in
{
  options.services.zoteroTwitterFulltext.enable = lib.mkEnableOption "the job that attaches the full text of Twitter posts saved to Zotero as a tagged child note, through the Zotero Web API and fxtwitter";

  config = lib.mkIf cfg.enable {
    sops.secrets.zotero_api_key = {
      sopsFile = ./secrets-${config.networking.hostName}.yaml;
      owner = user;
    };

    services.scheduledJobs.jobs.zotero-twitter-fulltext.description =
      "Zotero に保存した Twitter の投稿に全文ノートを付ける";

    launchd.user.agents.zotero-twitter-fulltext = {
      serviceConfig = {
        RunAtLoad = true;
        StartInterval = 1800;
        StandardOutPath = "/var/tmp/zotero-twitter-fulltext.log";
        StandardErrorPath = "/var/tmp/zotero-twitter-fulltext.log";
      };
      script = ''
        ${config.services.scheduledJobs.jobs.zotero-twitter-fulltext.guard}
        exec ${pkgs.python3}/bin/python3 -I -u ${./sync.py} ${config.sops.secrets.zotero_api_key.path} ${stateFile}
      '';
    };
  };
}
