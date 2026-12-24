{
  config,
  herdrPackage,
  lib,
  pkgs,
  ...
}:

let
  herdrAttachments = pkgs.callPackage ./drv.nix { inherit herdrPackage; };
in
{
  home.packages = [ herdrAttachments ];

  home.activation.herdr-attachments-manifest =
    lib.hm.dag.entryBetween [ "herdr-plugins-install" ] [ "linkGeneration" ]
      ''
        run ${pkgs.coreutils}/bin/install -D -m 644 ${./plugin/herdr-plugin.toml} \
          "${config.home.homeDirectory}/.config/herdr/attachments-plugin/herdr-plugin.toml"
      '';

  home.file."${config.home.homeDirectory}/.config/herdr/attachments-plugin/bin/herdr-attachments".source =
    "${herdrAttachments}/bin/herdr-attachments";

  home.file."${config.home.homeDirectory}/.config/herdr/plugins/config/herdr-attachments/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/attachments/config.toml";
}
