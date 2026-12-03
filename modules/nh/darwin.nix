{ config, lib, ... }:
{
  services.scheduledJobs.jobs =
    lib.mkIf config.home-manager.users.${config.system.primaryUser}.custom.nh.enable
      {
        nh-clean.description = "古い Nix 世代を消す (nh clean user)";
      };
}
