{
  config,
  lib,
  pkgs,
  ...
}:

let
  launcherDir = "/Library/Application Support/nix-launchd-names";

  named =
    job:
    let
      args = job.serviceConfig.ProgramArguments;
    in
    args != null
    && builtins.elem (baseNameOf (builtins.head args)) [
      "sh"
      "bash"
    ];

  launcherPath = job: "${launcherDir}/${job.serviceConfig.Label}";

  plists = lib.mapAttrs' (
    _: job:
    lib.nameValuePair "${job.serviceConfig.Label}.plist" {
      text = lib.mkForce (
        lib.generators.toPlist { escape = true; } (
          job.serviceConfig
          // lib.optionalAttrs (named job) {
            ProgramArguments = [ (launcherPath job) ] ++ builtins.tail job.serviceConfig.ProgramArguments;
          }
        )
      );
    }
  );

  jobs =
    lib.attrValues config.launchd.daemons
    ++ lib.attrValues config.launchd.agents
    ++ lib.attrValues config.launchd.user.agents;

  installLauncher =
    job:
    let
      launcher = pkgs.writeText "launcher" ''
        #!/bin/sh
        exec ${lib.escapeShellArg (builtins.head job.serviceConfig.ProgramArguments)} "$@"
      '';
    in
    "install -m 755 ${launcher} ${lib.escapeShellArg (launcherPath job)}";
in
{
  environment.launchDaemons = plists config.launchd.daemons;
  environment.launchAgents = plists config.launchd.agents;
  environment.userLaunchAgents = plists config.launchd.user.agents;

  system.activationScripts.extraActivation.text = ''
    install -d -m 755 ${lib.escapeShellArg launcherDir}
    ${lib.concatMapStringsSep "\n" installLauncher (lib.filter named jobs)}
  '';
}
