{
  config,
  lib,
  pkgs,
  ...
}:

let
  launcherDir = "${config.home.homeDirectory}/Library/Application Support/nix-launchd-names";

  launcher = pkgs.writeText "launcher" ''
    #!/bin/sh
    exec /bin/sh "$@"
  '';

  labels = lib.mapAttrsToList (_: agent: agent.config.Label) (
    lib.filterAttrs (_: agent: agent.enable) config.launchd.agents
  );
in
{
  config = lib.mkIf pkgs.stdenv.hostPlatform.isDarwin {
    home.extraBuilderCommands = lib.mkAfter ''
      upstreamAgents=$(readlink "$out/LaunchAgents")
      rm "$out/LaunchAgents"
      mkdir "$out/LaunchAgents"
      for plist in "$upstreamAgents"/*.plist; do
        [ -e "$plist" ] || continue
        name=''${plist##*/}
        LAUNCHER=${lib.escapeShellArg launcherDir}/''${name%.plist} ${pkgs.gawk}/bin/awk '
          /<key>ProgramArguments<\/key>/ { inArguments = 1 }
          inArguments && sub("<string>/bin/sh</string>", "<string>" ENVIRON["LAUNCHER"] "</string>") {
            inArguments = 0
            renamed = 1
          }
          { print }
          END { if (!renamed) { print FILENAME ": ProgramArguments does not start with /bin/sh; adapt modules/launchd-names/home.nix to the new home-manager launch form" > "/dev/stderr"; exit 1 } }
        ' "$plist" >"$out/LaunchAgents/$name"
      done
    '';

    home.activation.installLaunchdLaunchers =
      lib.hm.dag.entryBetween [ "setupLaunchAgents" ] [ "writeBoundary" ]
        (
          lib.concatMapStringsSep "\n" (
            label: "run install -D -m 755 ${launcher} ${lib.escapeShellArg "${launcherDir}/${label}"}"
          ) labels
        );
  };
}
