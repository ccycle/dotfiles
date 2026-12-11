{
  config,
  lib,
  username,
  inputs,
  ...
}:

{
  imports = [
    inputs.sops-nix.darwinModules.sops
    ./secret-hash-check/darwin.nix
  ];

  config = lib.mkIf (username != "") {
    sops.age.keyFile = "${config.users.users.${username}.home}/.config/sops/age/keys.txt";
    # Since we are not using SSH keys for sops, we can disable this to avoid warnings/errors
    sops.age.sshKeyPaths = [ ];
    sops.gnupg.sshKeyPaths = [ ];

    assertions = lib.mapAttrsToList (name: daemon: {
      assertion =
        !(
          daemon.serviceConfig.RunAtLoad == true
          && daemon.serviceConfig.KeepAlive != true
          && lib.any (secret: lib.hasInfix secret.path daemon.script) (lib.attrValues config.sops.secrets)
          && !(lib.hasInfix "for sops_secret in" daemon.script)
        );
      message = "launchd.daemons.${name} reads a sops secret at load without restarting on failure. launchd starts it in parallel with org.nixos.sops-install-secrets at boot, so call `import utils/waitForSecrets.nix [ <secret paths> ]` in its script before reading a secret.";
    }) config.launchd.daemons;
  };
}
