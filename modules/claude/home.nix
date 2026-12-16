{
  pkgs,
  lib,
  inputs,
  config,
  osConfig,
  ...
}:
let
  tokenUsage = osConfig.services.tokenUsage;
  settings = pkgs.writeText "claude-settings.json" (
    builtins.toJSON (
      lib.recursiveUpdate (lib.importJSON ./settings.json) (
        lib.optionalAttrs tokenUsage.enable tokenUsage.claudeSettings
      )
    )
  );
  # Upstream prepends an unwrapped gh to PATH, which would bypass the rbw read-only wrapper in ../git/github/gh/home.nix: https://github.com/ryoppippi/nix-claude-code/blob/6eb6dfee5454cf5270d6d94bb453cb6e956b3ef7/flake.nix#L35
  claude = inputs.nix-claude-code.packages.${pkgs.stdenv.hostPlatform.system}.default.override {
    additionalPaths = [ "${pkgs.poppler-utils}/bin" ];
  };
in
{
  home.packages = [
    (pkgs.writeShellScriptBin "claude" ''
      exec ${claude}/bin/claude --settings ${settings} "$@"
    '')
  ];

  home.file."${config.home.homeDirectory}/.claude/hooks".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/claude/hooks";

  programs.git.ignores = [
    ".claude/worktrees/"
  ];
}
