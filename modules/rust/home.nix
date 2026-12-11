{ lib, pkgs, ... }:

{
  home.packages = [ pkgs.rustup ];

  home.sessionSearchVariables.LIBRARY_PATH = lib.mkIf pkgs.stdenv.isDarwin [
    (lib.makeLibraryPath [ pkgs.libiconv ])
  ];
}
