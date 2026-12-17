{ pkgs, ... }:
{
  programs.zsh.shellAliases = { };
  home.packages = with pkgs; [
    cabal-install
    # haskellPackages.cabal-plan
  ];
  programs.git.ignores = [
    "dist-newstyle"
    ".cabal"
  ];
}
