{
  config,
  lib,
  pkgs,
  ...
}:
let
  baseSettings = builtins.fromJSON (builtins.readFile ./settings.json);
  declaredSettings = baseSettings // {
    trustedWorkspaces =
      (baseSettings.trustedWorkspaces or [ ])
      ++ lib.optionals (config.custom.dotfiles.dir != "") [ config.custom.dotfiles.dir ];
  };
  declaredSettingsFile = pkgs.writeText "antigravity-cli-settings.json" (
    builtins.toJSON declaredSettings
  );
in
{
  # The installer script (./install.sh) is exposed below as ~/.local/bin/agy-install
  # to install the agy binary imperatively (official docs:
  # https://antigravity.google/docs/cli/install/). Because the Nix package only
  # exists in nixpkgs-unstable and agy self-updates in the background on every
  # run, home-manager manages only the installer entrypoint, a thin PATH wrapper
  # for herdr worktree trust and Nix sandbox access, and merges settings.json
  # (see design.md).
  home.file.".local/bin/agy-install".source = ./install.sh;

  home.packages = [
    (pkgs.writeShellScriptBin "agy" ''
      export PATH="${pkgs.jq}/bin:$PATH"
      exec ${pkgs.bash}/bin/bash ${./agy-wrapper.sh} "$@"
    '')
  ];

  home.activation.antigravityCliSettings = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    PATH="${pkgs.jq}/bin:$PATH" ${pkgs.bash}/bin/bash ${./merge-settings.sh} \
      ${declaredSettingsFile} "$HOME/.gemini/antigravity-cli/settings.json"
  '';

  home.activation.antigravityCliHooks = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    PATH="${pkgs.jq}/bin:$PATH" ${pkgs.bash}/bin/bash ${./merge-hooks.sh} \
      ${./hooks.json} "$HOME/.gemini/config/hooks.json"
  '';

  home.activation.antigravityCliCheck = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
    if [ ! -x "$HOME/.local/bin/agy" ]; then
      echo "Warning: agy not found at ~/.local/bin/agy -- install it with: agy-install" >&2
    fi
  '';
}
