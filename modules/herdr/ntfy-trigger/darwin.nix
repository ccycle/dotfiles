{ config, lib, ... }:
{
  services.scheduledJobs.jobs =
    lib.mkIf config.home-manager.users.${config.system.primaryUser}.custom.herdr.ntfyTrigger.enable
      {
        herdr-ntfy-trigger = {
          description = "アラートごとに herdr で調査エージェントを起動する (無効でも ntfy の通知は届く)";
          trigger = "ntfy のアラート通知ごと";
          choice = {
            label = "起動先";
            default = "local-pi";
            options = [
              {
                value = "local-pi";
                label = "ローカル LLM (pi / oMLX・停止時は Claude)";
              }
              {
                value = "local-pi-only";
                label = "ローカル LLM のみ (pi / oMLX)";
              }
              {
                value = "auto";
                label = "クォータ自動ルーティング (--weight light)";
              }
              {
                value = "claude";
                label = "Claude Code";
              }
            ];
          };
        };
      };
}
