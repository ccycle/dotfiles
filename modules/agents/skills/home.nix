{
  config,
  lib,
  pkgs,
  ...
}:
let
  targetDirs = [
    ".claude/skills" # Claude Code
    ".agents/skills" # Pi
    ".gemini/config/skills" # Antigravity CLI (agy)
  ];
  homeRelative = map (dir: "${config.home.homeDirectory}/${dir}") targetDirs;
in
{
  imports = [ ./html-report/home.nix ];

  home.activation.linkSkills = lib.mkIf (config.custom.dotfiles.dir != "") (
    lib.hm.dag.entryAfter [ "linkGeneration" ] ''
      ${pkgs.bash}/bin/bash ${./link-skills.sh} ${lib.escapeShellArg config.custom.dotfiles.dir} ${lib.escapeShellArgs homeRelative}
    ''
  );

  home.activation.removeStaleSkillsContainerSymlink = lib.hm.dag.entryBefore [ "checkLinkTargets" ] ''
    for dir in ${lib.escapeShellArgs homeRelative}; do
      if [[ -L "$dir" ]]; then
        rm -f "$dir"
      fi
    done
  '';
}
