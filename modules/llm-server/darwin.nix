{ config, lib, ... }:

with lib;

let
  warnIfVolumeMissing = import ../../utils/warnIfVolumeMissing.nix;
  vol = warnIfVolumeMissing lib "llm-server" (config.custom.storage.volumes.llm-server or "");
  cfg = config.services.llm-server;
in
{
  imports = [
    ./options.nix
    ./self-healing/darwin.nix
  ];

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = vol != "";
        message = "custom.storage.volumes.llm-server must be set in the host module (modules/<host>/darwin.nix)";
      }
    ];

    services.llm-server.modelsDir = mkDefault vol;
    services.llm-server.mountPoint = mkIf (hasPrefix "/Volumes/" vol) (mkDefault vol);
  };
}
