{ pkgs, ... }:

let
  forgejo-cli = pkgs.forgejo-cli.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [ ./token-command.patch ];
  });
in
{
  home.packages = [
    (pkgs.symlinkJoin {
      name = "forgejo-cli-rbw";
      paths = [ forgejo-cli ];
      nativeBuildInputs = [ pkgs.makeWrapper ];
      postBuild = ''
        wrapProgram $out/bin/fj --set FJ_TOKEN_COMMAND "${pkgs.rbw}/bin/rbw get"
      '';
    })
  ];
}
