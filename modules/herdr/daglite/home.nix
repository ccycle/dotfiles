{
  config,
  herdrPackage,
  lib,
  pkgs,
  ...
}:

let
  daglite = pkgs.callPackage ./drv.nix { inherit herdrPackage; };
  source = "${config.custom.dotfiles.dir}/modules/herdr/daglite";
in
{
  home.packages = [ daglite ];

  home.file."${config.home.homeDirectory}/.config/herdr/daglite-plugin/herdr-plugin.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${source}/plugin/herdr-plugin.toml";

  home.activation.daglite-plugin-bin = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    run mkdir -p "${source}/plugin/bin"
    run ln -sfn "${config.home.profileDirectory}/bin/daglite" "${source}/plugin/bin/daglite"
  '';

  home.file."${config.home.homeDirectory}/.config/herdr/plugins/config/daglite/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${source}/config.toml";

  home.activation.daglite-state-move =
    lib.hm.dag.entryBetween [ "installPackages" ] [ "writeBoundary" ]
      ''
        if [ -e "${config.xdg.stateHome}/herdr-graph/issues.db" ] && [ ! -e "${config.xdg.stateHome}/daglite" ]; then
          run mv "${config.xdg.stateHome}/herdr-graph" "${config.xdg.stateHome}/daglite"
        fi
      '';
}
