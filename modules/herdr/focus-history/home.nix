{
  config,
  herdrPackage,
  pkgs,
  ...
}:

let
  focusHistory = pkgs.callPackage ./drv.nix { inherit herdrPackage; };
in
{
  home.packages = [ focusHistory ];

  launchd.agents.herdr-focus-history = {
    enable = true;
    config = {
      ProgramArguments = [
        "${focusHistory}/bin/herdr-focus-history"
        "watch"
      ];
      RunAtLoad = true;
      KeepAlive = true;
      StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/herdr-focus-history.log";
    };
  };
}
