{ pkgs, ... }:

let
  rbwWithTerminalEditor = pkgs.symlinkJoin {
    name = "rbw-terminal-editor";
    paths = [ pkgs.rbw ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    meta.mainProgram = "rbw";
    postBuild = ''
      wrapProgram $out/bin/rbw --set VISUAL /usr/bin/vi --run '
        case "''${1:-}" in
        get | code | totp | list | ls | search | add | generate | gen | edit | remove | rm | history)
          if [ "''${HERDR_ENV:-}" = 1 ] && [ ! -t 2 ] && ! ${pkgs.rbw}/bin/rbw unlocked 2>/dev/null; then
            echo "rbw: the vault is locked and no terminal is attached, so refusing rather than blocking on a pinentry prompt nobody may see. Agent push, signing, fj, gh and bws do not need rbw. For anything else, do not ask the user in chat to run rbw unlock: use the herdr-tab-handoff skill to pre-type rbw unlock in a new Herdr tab, then confirm with rbw unlocked and retry." >&2
            exit 1
          fi
          ;;
        esac'
    '';
  };
in
{
  home.packages = with pkgs; [
    bws
    cacert
    gawk
    gnugrep
    htop
    ijq
    jq
    nmap
    p7zip
    platinum-searcher
    poppler-utils
    rbwWithTerminalEditor
    remarshal
    rename
    ripgrep
    shellcheck
    sl
    tree
    unar
    wget
    yq-go
    zstd
  ];
}
