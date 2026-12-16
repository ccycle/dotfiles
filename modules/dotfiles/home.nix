{
  config,
  lib,
  dotfilesDir,
  ...
}:
with lib;

let
  cfg = config.custom.dotfiles;
in
{
  options.custom.dotfiles.dir = mkOption {
    type = types.str;
    default = "";
    description = "Absolute path to the dotfiles repository checkout directory.";
  };

  config = mkIf (dotfilesDir != "") {
    custom.dotfiles.dir = dotfilesDir;
    xdg.configFile."git/dotfiles/gitconfig".text = ''
      [includeIf "gitdir:${dotfilesDir}/.git"]
          path = ${dotfilesDir}/modules/dotfiles/gitconfig
      [includeIf "gitdir:${dotfilesDir}/.git/"]
          path = ${dotfilesDir}/modules/dotfiles/gitconfig
    '';
  };
}
