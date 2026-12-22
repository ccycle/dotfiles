{ lib, ... }:

{
  options.custom.pf = {
    enable = lib.mkEnableOption "pf anchor that drops inbound traffic except from loopback, the tailnet, and listed exceptions";

    tailscaleUdpPort = lib.mkOption {
      type = lib.types.port;
      description = "UDP port tailscaled listens on for direct WireGuard peer connections.";
    };

    hostVmSubnets = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      description = "CIDRs of VM and container bridges on this host whose guests may reach any host port.";
    };

    lanTcpAllow = lib.mkOption {
      type = lib.types.listOf (
        lib.types.submodule {
          options = {
            source = lib.mkOption {
              type = lib.types.str;
              description = "Source CIDR on the LAN.";
            };
            port = lib.mkOption {
              type = lib.types.port;
              description = "Destination TCP port on this host.";
            };
          };
        }
      );
      description = "TCP ports reachable from LAN sources that are not on the tailnet.";
    };
  };
}
