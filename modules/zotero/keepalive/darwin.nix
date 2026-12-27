{
  config,
  lib,
  pkgs,
  ...
}:

{
  options.services.zoteroKeepalive.enable = lib.mkEnableOption "keeping Zotero.app running so `zot --local` can reach it";

  config = lib.mkIf config.services.zoteroKeepalive.enable {
    launchd.user.agents.zotero-keepalive = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/tmp/zotero-keepalive.log";
        StandardErrorPath = "/var/tmp/zotero-keepalive.log";
      };
      script = ''
        exec /usr/bin/open -W -j -g "${pkgs.brewCasks.zotero}/Applications/Zotero.app"
      '';
    };
  };
}
