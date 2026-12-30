{
  config,
  herdrPackage,
  lib,
  pkgs,
  ...
}:

let
  herdrGraph = pkgs.callPackage ./drv.nix { inherit herdrPackage; };
  source = "${config.custom.dotfiles.dir}/modules/herdr/graph";
in
{
  home.packages = [ herdrGraph ];

  home.file."${config.home.homeDirectory}/.config/herdr/graph-plugin/herdr-plugin.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${source}/plugin/herdr-plugin.toml";

  home.activation.herdr-graph-plugin-bin = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    run mkdir -p "${source}/plugin/bin"
    run ln -sfn "${config.home.profileDirectory}/bin/herdr-graph" "${source}/plugin/bin/herdr-graph"
  '';

  home.file."${config.home.homeDirectory}/.config/herdr/plugins/config/herdr-graph/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${source}/config.toml";
}
