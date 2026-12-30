{
  herdrPackage,
  config,
  lib,
  pkgs,
  ...
}:

{
  imports = [
    ./options.nix
    ./attachments/home.nix
    ./focus-history/home.nix
    ./daglite/home.nix
    ./ntfy-trigger/home.nix
    ./side-panel/home.nix
  ];

  home.packages = [
    herdrPackage
    # Optional external renderers for herdr-file-viewer (markdown/diff/syntax highlighting)
    pkgs.glow
    pkgs.delta
    pkgs.bat
  ];

  programs.zsh.initContent = ''
    source <(${herdrPackage}/bin/herdr completion zsh)
  '';

  home.file."${config.home.homeDirectory}/.config/herdr/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/config.toml";

  home.file."${config.home.homeDirectory}/.config/herdr/scripts/order-workspaces.sh".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/order-workspaces.sh";

  home.file."${config.home.homeDirectory}/.config/herdr/plugins/config/persiyanov.reviewr/config.toml".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/reviewr-config.toml";

  home.file."${config.home.homeDirectory}/.config/herdr/scripts/open-top.sh".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/open-top.sh";

  home.file."${config.home.homeDirectory}/.config/herdr/scripts/prompt-top.sh".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/prompt-top.sh";

  home.file."${config.home.homeDirectory}/.config/herdr/scripts/command-palette.py".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/herdr/command-palette.py";

  home.file."${config.home.homeDirectory}/.config/herdr/top.env".source =
    config.lib.file.mkOutOfStoreSymlink config.custom.herdr.top.envFile;

  home.file.".local/bin/herdr-install-plugins".source = ./install-plugins.sh;

  home.file.".local/bin/dagr".source =
    config.lib.file.mkOutOfStoreSymlink "${config.home.homeDirectory}/.local/share/herdr-dagr/bin/dagr";

  home.activation.herdr-plugins-install = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    PATH="${herdrPackage}/bin:${pkgs.jq}/bin:${pkgs.rustup}/bin:/usr/bin:/bin:$PATH" \
      ${pkgs.bash}/bin/bash ${./install-plugins.sh} --activation
  '';

  # herdr ships a built-in agent-state integration for pi (writes
  # ~/.pi/agent/extensions/herdr-agent-state.ts), analogous to the Claude
  # integration installed separately by herdr itself. Install/update it here
  # so pi panes get agent-panel labels, state tracking, and `herdr agent
  # start --kind pi` detection like claude already has.
  home.activation.herdr-pi-integration-install = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    if "${herdrPackage}/bin/herdr" integration status 2>/dev/null | grep -q "^pi: current"; then
      echo "[herdr-pi-integration-install] already up to date, skipping"
    else
      echo "[herdr-pi-integration-install] installing pi integration"
      if "${herdrPackage}/bin/herdr" integration install pi; then
        echo "[herdr-pi-integration-install] install succeeded"
      else
        echo "[herdr-pi-integration-install] Warning: install failed. Run 'herdr integration install pi' manually."
      fi
    fi
  '';

  home.activation.herdr-antigravity-integration-install =
    lib.hm.dag.entryAfter [ "linkGeneration" ]
      ''
        PATH="${pkgs.jq}/bin:$PATH" ${pkgs.bash}/bin/bash ${./install-antigravity-integration.sh} \
          "${herdrPackage}/bin/herdr" "$HOME/.gemini/config"
      '';
}
