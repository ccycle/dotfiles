{ lib, ... }:
{
  options.custom.power.startUpOnPowerConnect.enable = lib.mkEnableOption ''
    starting up whenever power is connected (pmset autorestartatconnect 1).
    Enable only on hosts whose pmset supports the autorestartatconnect key
  '';
}
