{
  config,
  pkgs,
  herdrPackage,
  ...
}:
let
  retroTrigger = pkgs.writeShellApplication {
    name = "retro-trigger";
    runtimeInputs = [
      herdrPackage
      pkgs.coreutils
      pkgs.git
      pkgs.gnugrep
      pkgs.jq
    ];
    text = builtins.readFile ./scripts/retro-trigger.sh;
  };
  logFile = "${config.home.homeDirectory}/Library/Logs/retro-trigger.log";
in
{
  home.packages = [ retroTrigger ];

  launchd.agents.retro-trigger = {
    enable = true;
    config = {
      ProgramArguments = [ "${retroTrigger}/bin/retro-trigger" ];
      StartInterval = 300;
      RunAtLoad = true;
      StandardOutPath = logFile;
      StandardErrorPath = logFile;
    };
  };
}
