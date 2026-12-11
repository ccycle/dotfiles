{ config, lib, ... }:
{
  imports = [ ./options.nix ];

  config = lib.mkIf config.custom.power.startUpOnPowerConnect.enable {
    system.activationScripts.power.text = lib.mkAfter ''
      if ! /usr/bin/pmset -g | grep -Eq '^[[:space:]]*autorestartatconnect[[:space:]]+1$'; then
        echo "enabling start up when power is connected..." >&2
        /usr/bin/pmset -a autorestartatconnect 1
      fi
    '';
  };
}
