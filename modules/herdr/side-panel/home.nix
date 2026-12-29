{
  config,
  herdrPackage,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.custom.herdr.sidePanel;
  extensionDir = "${config.home.homeDirectory}/.local/share/herdr-side-panel/extension";
  herdrSide = pkgs.writeShellApplication {
    name = "herdr-side";
    runtimeInputs = [
      herdrPackage
      pkgs.fzf
      pkgs.jq
    ];
    text = builtins.readFile ./herdr-side.sh;
  };
  configJs = pkgs.writeText "config.js" "export const port = ${toString cfg.port};\n";
in
{
  imports = [ ./options.nix ];

  config = lib.mkIf cfg.enable {
    home.packages = [ herdrSide ];

    launchd.agents.herdr-side-panel = {
      enable = true;
      config = {
        ProgramArguments = [
          "${pkgs.ttyd}/bin/ttyd"
          "--interface"
          "lo0"
          "--port"
          (toString cfg.port)
          "--writable"
          "--url-arg"
          "--check-origin"
          "--client-option"
          "disableLeaveAlert=true"
          "${herdrSide}/bin/herdr-side"
        ];
        EnvironmentVariables = {
          PATH = "${config.home.profileDirectory}/bin:/usr/bin:/bin";
          LANG = "en_US.UTF-8";
        };
        RunAtLoad = true;
        KeepAlive = true;
        StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/herdr-side-panel.log";
      };
    };

    home.activation.herdr-side-panel-extension = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
      run mkdir -p ${lib.escapeShellArg extensionDir}
      run install -m 644 ${./extension}/* ${lib.escapeShellArg extensionDir}/
      run install -m 644 ${configJs} ${lib.escapeShellArg extensionDir}/config.js
    '';
  };
}
