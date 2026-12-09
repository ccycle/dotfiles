{ config, lib, ... }:

let
  owners = config.networking.loopbackPorts;
  ownersByPort = lib.groupBy (owner: toString owners.${owner}) (lib.attrNames owners);
  collisions = lib.filterAttrs (_: names: lib.length names > 1) ownersByPort;

  bindOrUpstream = "(--[a-zA-Z.-]+=|reverse_proxy +|forward_auth +)127\\.0\\.0\\.1:([0-9]+)";
  portsIn =
    text: map lib.last (lib.filter lib.isList (builtins.split bindOrUpstream (toString text)));
  scanned =
    lib.mapAttrs' (name: v: lib.nameValuePair "/etc/${name}" v.text) (
      lib.filterAttrs (name: _: lib.hasPrefix "caddy/sites/" name) config.environment.etc
    )
    // lib.mapAttrs' (
      name: v: lib.nameValuePair "launchd daemon ${name}" v.script
    ) config.launchd.daemons
    // lib.mapAttrs' (
      name: v: lib.nameValuePair "launchd agent ${name}" v.script
    ) config.launchd.user.agents;
  usedPorts = lib.groupBy (hit: hit.port) (
    lib.concatLists (
      lib.mapAttrsToList (source: text: map (port: { inherit port source; }) (portsIn text)) scanned
    )
  );
  registeredPorts = map toString (lib.attrValues owners);
  unregistered = lib.filterAttrs (port: _: !lib.elem port registeredPorts) usedPorts;
in
{
  options.networking.loopbackPorts = lib.mkOption {
    type = lib.types.attrsOf lib.types.port;
    default = { };
    description = "Loopback ports bound on this host, keyed by the owning service. Every service that binds a 127.0.0.1 port registers it here so two owners of one port fail evaluation.";
  };

  config.assertions =
    lib.mapAttrsToList (port: names: {
      assertion = false;
      message = "Loopback port ${port} is registered by ${lib.concatStringsSep " and " names} in networking.loopbackPorts. Move all but one of them to a free port (list the taken ones with: nix eval .#darwinConfigurations.<profile>.config.networking.loopbackPorts).";
    }) collisions
    ++ lib.mapAttrsToList (port: hits: {
      assertion = false;
      message = "Loopback port ${port} is bound or proxied in ${
        lib.concatStringsSep ", " (lib.unique (map (hit: hit.source) hits))
      } but is not in networking.loopbackPorts. Add `networking.loopbackPorts.<owner> = ${port};` in the module that owns the port, so a new module cannot pick it by accident.";
    }) unregistered;
}
