{ lib, ... }:

{
  options.custom.herdr.ntfyTrigger = {
    enable = lib.mkEnableOption "an agent started in herdr for each new alert on an ntfy topic";

    serverUrl = lib.mkOption {
      type = lib.types.str;
      description = "Base URL of the ntfy server; must be a tailnet URL.";
    };

    topic = lib.mkOption {
      type = lib.types.str;
      description = "The one ntfy topic that starts agents.";
    };

    dedupeSeconds = lib.mkOption {
      type = lib.types.ints.positive;
      description = "An alert name that started an agent starts no other agent for this long.";
    };
  };
}
