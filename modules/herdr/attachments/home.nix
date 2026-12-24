{
  herdrPackage,
  pkgs,
  ...
}:

let
  herdrAttachments = pkgs.callPackage ./drv.nix { inherit herdrPackage; };
in
{
  home.packages = [ herdrAttachments ];
}
