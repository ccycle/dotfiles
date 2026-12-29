{ lib, ... }:

{
  options.custom.herdr.sidePanel = {
    enable = lib.mkEnableOption "a loopback ttyd that attaches a Chrome side panel to the herdr agent of the current tab's workspace";

    port = lib.mkOption {
      type = lib.types.port;
      description = "Loopback port ttyd listens on; the Chrome extension's config.js gets the same value.";
    };
  };
}
