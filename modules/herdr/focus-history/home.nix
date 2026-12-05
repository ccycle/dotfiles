{
  config,
  herdrPackage,
  pkgs,
  ...
}:

let
  focusHistory = pkgs.writeShellApplication {
    name = "herdr-focus-history";
    runtimeInputs = [
      herdrPackage
      pkgs.python3
    ];
    text = ''
      exec python3 -I ${./focus_history.py} "$@"
    '';
  };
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
