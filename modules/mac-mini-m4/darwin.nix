{
  lib,
  ...
}:

{
  networking.hostName = "mac-mini-m4";

  # No local GUI session ever available (see modules/pinentry/darwin.nix).
  custom.pinentry.headless = true;

  custom.dotfiles.dir = lib.mkDefault "/Users/ccycle/repositories/github.com/ccycle/dotfiles";
  custom.storage.volumes = lib.mkDefault {
    opencloud = "/Volumes/KIOXIA";
    monitoring = "/Volumes/KIOXIA";
    immich = "/Volumes/KIOXIA";
    restic-backup = "/Volumes/KIOXIA";
  };
  services.comin.enable = true;
  custom.power.startUpOnPowerConnect.enable = true;
  custom.attic.useHomeCache = true;

  services.tailscale.splitDns.enable = true;
  services.opencloud.enable = false;
  services.opencloud.image = "opencloudeu/opencloud-rolling:9.2.0";
  services.caddy.enable = true;
  custom.dnsmasq.enable = true;
  services.immich.enable = false;
  custom.kiac.enable = true;
  # The LAN router, same resolver the host itself uses (scutil --dns).
  custom.kiac.dnsServers = [ "192.168.10.1" ];
  services.pocket-id.enable = false;
  services.resticBackup.receiver = {
    enable = true;
    writerUser = "mac-mini-m4-pro";
  };
  services.monitoring.enable = true;
  services.monitoring.notify.ntfyHost = "mac-mini-m4-pro";
  services.monitoring.notify.topic = "alerts";
  services.monitoring.federate.hosts = [ ];
}
