{
  config,
  herdrPackage,
  lib,
  pkgs,
  ...
}:

let
  herdrGraphs = pkgs.callPackage ./drv.nix { inherit herdrPackage; };
  source = "${config.custom.dotfiles.dir}/modules/herdr/graphs";
in
{
  home.packages = [ herdrGraphs ];

  home.file."${config.home.homeDirectory}/.config/herdr/graphs-plugin/herdr-plugin.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${source}/plugin/herdr-plugin.toml";

  home.activation.herdr-graphs-plugin-bin = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    run mkdir -p "${source}/plugin/bin"
    run ln -sfn "${config.home.profileDirectory}/bin/herdr-graphs" "${source}/plugin/bin/herdr-graphs"
  '';

  home.file."${config.home.homeDirectory}/.config/herdr/plugins/config/herdr-graphs/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${source}/config.toml";
}
