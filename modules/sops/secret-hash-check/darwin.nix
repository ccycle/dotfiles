{
  config,
  lib,
  pkgs,
  username,
  ...
}:

let
  secretPathEntries = lib.concatStrings (
    lib.mapAttrsToList (
      name: secret: "[${lib.escapeShellArg name}]=${lib.escapeShellArg secret.path} "
    ) config.sops.secrets
  );
  secretHashCheck = pkgs.writeShellApplication {
    name = "secret-hash-check";
    runtimeInputs = [
      pkgs.coreutils
      pkgs.docker
    ];
    text = ''
      declare -A secret_paths=(${secretPathEntries})
    ''
    + builtins.readFile ./secret-hash-check.sh;
  };
in
{
  config = lib.mkIf (username != "") {
    environment.systemPackages = [ secretHashCheck ];
    security.sudo.extraConfig = ''
      ${username} ALL=(root) NOPASSWD: /run/current-system/sw/bin/secret-hash-check
    '';
  };
}
