{ config, lib, ... }:
{
  services.scheduledJobs.jobs =
    lib.mkIf config.home-manager.users.${config.system.primaryUser}.custom.herdr.ntfyTrigger.enable
      {
        herdr-ntfy-trigger = {
          description = "アラートごとに herdr で調査エージェントを起動する (無効でも ntfy の通知は届く)";
          trigger = "ntfy のアラート通知ごと";
        };
      };
}
