{ config, lib, ... }:

let
  cfg = config.services.resticBackup;
  sopsFile = ./secrets-${config.networking.hostName}.yaml;
in
{
  imports = [
    ./options.nix
    ./receiver/darwin.nix
    ./sender/darwin.nix
  ];

  config = lib.mkMerge [
    (lib.mkIf (cfg.receiver.enable || cfg.sender.enable) {
      sops.secrets.restic_repository_password.sopsFile = sopsFile;
    })
    (lib.mkIf cfg.receiver.enable {
      sops.secrets.restic_rest_htpasswd.sopsFile = sopsFile;
    })
    (lib.mkIf cfg.sender.enable {
      sops.secrets.restic_rest_password.sopsFile = sopsFile;
    })
  ];
}
