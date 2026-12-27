{ config, lib, ... }:

let
  user = lib.escapeShellArg config.system.primaryUser;
  remover = "${./remove-retired.sh}";
  upstreamLaunchdStep = "setting up launchd services...";
  activation = lib.splitString upstreamLaunchdStep (
    builtins.unsafeDiscardStringContext config.system.activationScripts.script.text
  );
in
{
  system.activationScripts.extraActivation.text = ''
    ${remover} /run/current-system ${config.system.build.launchd} /Library ${user} ~${user}/Library/LaunchAgents
  '';

  assertions = [
    {
      assertion =
        lib.length activation == 2
        && lib.hasInfix (builtins.unsafeDiscardStringContext remover) (lib.head activation);
      message = "modules/system/launchd-removal: remove-retired.sh must run before nix-darwin's launchd step (found by \"${upstreamLaunchdStep}\"), which repoints /run/current-system; see its design.md.";
    }
  ];
}
