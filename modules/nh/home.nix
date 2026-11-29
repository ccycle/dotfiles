{
  config,
  osConfig,
  lib,
  ...
}:

let
  nh = config.programs.nh;
in
{
  programs.nh = {
    enable = true;
    clean.enable = true;
    clean.extraArgs = "--keep-since 4d --keep 3";
    flake = lib.mkIf (config.custom.dotfiles.dir != "") config.custom.dotfiles.dir;
  };

  launchd.agents.nh-clean.config.ProgramArguments = lib.mkForce [
    "/bin/sh"
    "-c"
    ''
      ${osConfig.services.scheduledJobs.jobs.nh-clean.guard}
      exec ${lib.getExe nh.package} clean user ${nh.clean.extraArgs}
    ''
  ];
}
