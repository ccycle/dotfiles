{
  herdrPackage,
  pkgs,
  ...
}:

let
  herdrContents = pkgs.writeShellApplication {
    name = "herdr-contents";
    runtimeInputs = [
      herdrPackage
      pkgs.python3
      pkgs.git
      pkgs.fzf
    ];
    text = ''
      exec python3 -I ${./contents.py} "$@"
    '';
  };
in
{
  home.packages = [ herdrContents ];
}
