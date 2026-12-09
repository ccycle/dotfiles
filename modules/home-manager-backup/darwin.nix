{ pkgs, ... }:
{
  home-manager.backupCommand = pkgs.writeShellScript "home-manager-backup" (
    builtins.readFile ./backup.sh
  );
}
