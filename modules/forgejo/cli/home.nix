{ pkgs, osConfig, ... }:

let
  forgejo-cli = pkgs.forgejo-cli.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [ ./token-command.patch ];
  });
  tokenCommand = pkgs.writeShellScript "fj-agent-token" ''
    case "$1" in
    forgejo.mac-mini-m4-pro.internal) exec ${pkgs.coreutils}/bin/cat ${osConfig.sops.secrets.agent-forgejo-token.path} ;;
    *) echo "fj-agent-token: no agent token for $1" >&2; exit 1 ;;
    esac
  '';
in
{
  home.packages = [
    (pkgs.symlinkJoin {
      name = "forgejo-cli-agent";
      paths = [ forgejo-cli ];
      nativeBuildInputs = [ pkgs.makeWrapper ];
      postBuild = ''
        wrapProgram $out/bin/fj --set FJ_TOKEN_COMMAND ${tokenCommand}
      '';
    })
  ];
}
