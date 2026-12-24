{
  config,
  herdrPackage,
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

  home.file."${config.home.homeDirectory}/.config/herdr/attachments-plugin/bin/herdr-attachments".source =
    "${herdrAttachments}/bin/herdr-attachments";

  home.file."${config.home.homeDirectory}/.config/herdr/plugins/config/herdr-attachments/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/attachments/config.toml";
}
