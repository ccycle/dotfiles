{ config, ... }:
{
  home.file."${config.home.homeDirectory}/.claude/CLAUDE.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/agents/rules/rules.md";

  home.file."${config.home.homeDirectory}/.claude/rules/loop-engineering.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/agents/rules/loop-engineering.md";

  home.file."${config.home.homeDirectory}/.cursor/rules/global-behavioral-rules.mdc".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/agents/rules/rules.md";

  home.file."${config.home.homeDirectory}/.cursor/rules/loop-engineering.mdc".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/agents/rules/loop-engineering.md";

  home.file."${config.home.homeDirectory}/.pi/agent/AGENTS.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/agents/rules/rules.md";

  home.file."${config.home.homeDirectory}/.gemini/GEMINI.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/agents/rules/rules.md";

  home.file."${config.home.homeDirectory}/.config/opencode/AGENTS.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/agents/rules/rules.md";
}
