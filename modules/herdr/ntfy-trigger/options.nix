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

    localHost = lib.mkOption {
      type = lib.types.str;
      description = "Host name this trigger runs on; its Prometheus and Loki answer on loopback.";
    };

    peerHosts = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      description = "Other hosts whose alerts reach the topic. Each needs a committed modules/monitoring/ca/<host>-root.pem, as services.monitoring.federate.hosts does.";
    };

    dedupeSeconds = lib.mkOption {
      type = lib.types.ints.positive;
      description = "An alert name that started an agent starts no other agent for this long.";
    };
  };
}
