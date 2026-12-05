{ config, lib, ... }:

let
  owners = config.networking.loopbackPorts;
  ownersByPort = lib.groupBy (owner: toString owners.${owner}) (lib.attrNames owners);
  collisions = lib.filterAttrs (_: names: lib.length names > 1) ownersByPort;
in
{
  options.networking.loopbackPorts = lib.mkOption {
    type = lib.types.attrsOf lib.types.port;
    default = { };
    description = "Loopback ports bound on this host, keyed by the owning service. Every service that binds a 127.0.0.1 port registers it here so two owners of one port fail evaluation.";
  };

  config.assertions = lib.mapAttrsToList (port: names: {
    assertion = false;
    message = "Loopback port ${port} is registered by ${lib.concatStringsSep " and " names} in networking.loopbackPorts. Move all but one of them to a free port (list the taken ones with: nix eval .#darwinConfigurations.<profile>.config.networking.loopbackPorts).";
  }) collisions;
}
