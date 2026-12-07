{
  lib,
  pkgs,
  ...
}:
{
  # The installer script (./install.sh) is exposed below as ~/.local/bin/agy-install
  # to install the agy binary imperatively (official docs:
  # https://antigravity.google/docs/cli/install/). Because the Nix package only
  # exists in nixpkgs-unstable and agy self-updates in the background on every
  # run, home-manager manages only the installer entrypoint and merges settings.json
  # (see design.md).
  home.file.".local/bin/agy-install".source = ./install.sh;

  home.activation.antigravityCliSettings = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    PATH="${pkgs.jq}/bin:$PATH" ${pkgs.bash}/bin/bash ${./merge-settings.sh} \
      ${./settings.json} "$HOME/.gemini/antigravity-cli/settings.json"
  '';

  home.activation.antigravityCliCheck = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
    if [ ! -x "$HOME/.local/bin/agy" ]; then
      echo "Warning: agy not found at ~/.local/bin/agy -- install it with: agy-install" >&2
    fi
  '';
}
