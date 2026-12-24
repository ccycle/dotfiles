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

  home.file."${config.home.homeDirectory}/.config/herdr/attachments-plugin/herdr-plugin.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/attachments/plugin/herdr-plugin.toml";

  home.activation.herdr-attachments-plugin-bin = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    run mkdir -p "${config.custom.dotfiles.dir}/modules/herdr/attachments/plugin/bin"
    run ln -sfn "${config.home.profileDirectory}/bin/herdr-attachments" \
      "${config.custom.dotfiles.dir}/modules/herdr/attachments/plugin/bin/herdr-attachments"
  '';

  home.file."${config.home.homeDirectory}/.config/herdr/plugins/config/herdr-attachments/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/attachments/config.toml";
}
