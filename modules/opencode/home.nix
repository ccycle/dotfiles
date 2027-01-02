{ config, lib, ... }:

let
  catalogs = [
    (builtins.fromJSON (builtins.readFile ../llm-server/catalog.json))
  ];

  providerFromCatalog = catalog: {
    name = catalog.provider.id;
    value = {
      npm = "@ai-sdk/openai-compatible";
      name = catalog.provider.name;
      options.baseURL = catalog.provider.baseURL;
      models = lib.mapAttrs (
        _: m:
        {
          name = m.name;
          limit = {
            context = m.contextLength;
            output = m.contextLength;
          };
        }
        // (lib.optionalAttrs (m ? reasoningEffort) {
          options.reasoningEffort = m.reasoningEffort;
        })
      ) catalog.models;
    };
  };

  opencodeConfig = {
    "$schema" = "https://opencode.ai/config.json";
    permission = {
      "*" = "allow";
      read = {
        "*" = "allow";
        "/etc/nix/nix-access-tokens.conf" = "deny";
        "/run/secrets/*" = "deny";
      };
      bash = {
        "*" = "allow";
        "shred *" = "deny";
        "wipefs *" = "deny";
        "dd *" = "deny";
        "sudo dd *" = "deny";
        "sudo rm *" = "deny";
        "sudo mkfs *" = "deny";
        "sudo fdisk *" = "deny";
        "sudo diskutil *" = "deny";
        "diskutil eraseDisk *" = "deny";
        "diskutil eraseVolume *" = "deny";
        "gh auth token*" = "deny";
        "rm -rf *" = "ask";
        "git reset --hard *" = "ask";
        "git clean -f *" = "ask";
        "git branch -D *" = "ask";
        "git push --force *" = "ask";
        "git push -f *" = "ask";
        "git credential *" = "ask";
        "gh repo delete *" = "ask";
        "gh auth logout *" = "ask";
        "gh secret *" = "ask";
        "diskutil *" = "ask";
        "truncate *" = "ask";
        "reboot *" = "ask";
        "shutdown *" = "ask";
        "halt *" = "ask";
        "sudo reboot *" = "ask";
        "sudo shutdown *" = "ask";
        "sops *" = "ask";
        "rbw get *" = "ask";
        "bws *" = "ask";
        "darwin-rebuild *" = "ask";
        "sudo darwin-rebuild *" = "ask";
        ".agents/skills/darwin-rebuild/scripts/*" = "ask";
        "./.agents/skills/darwin-rebuild/scripts/*" = "ask";
      };
    };
    plugin = [ "@dietrichgebert/ponytail" ];
    instructions =
      map (file: "${config.home.homeDirectory}/.config/opencode/memory/${file}") [
        "MEMORY.md"
        "USER.md"
        "IDENTITY.md"
      ]
      ++ [ "${config.custom.dotfiles.dir}/modules/agents/rules/loop-engineering.md" ];
    provider = (builtins.listToAttrs (map providerFromCatalog catalogs)) // {
      kimi = {
        npm = "@ai-sdk/openai-compatible";
        name = "kimi";
        options.baseURL = "https://api.moonshot.cn/v1";
        models = {
          "kimi-k2.5" = {
            name = "kimi k2.5";
          };
        };
      };
    };
  };
in
{
  home.file."${config.home.homeDirectory}/.config/opencode/opencode.json".text =
    builtins.toJSON opencodeConfig;

  home.file."${config.home.homeDirectory}/.config/opencode/plugins/herdr-guards.js".source =
    ./herdr-guards.js;

  home.file."${config.home.homeDirectory}/.config/opencode/memory/MEMORY.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/opencode/memory/MEMORY.md";

  home.file."${config.home.homeDirectory}/.config/opencode/memory/USER.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/opencode/memory/USER.md";

  home.file."${config.home.homeDirectory}/.config/opencode/memory/IDENTITY.md".source =
    config.lib.file.mkOutOfStoreSymlink "${config.custom.dotfiles.dir}/modules/opencode/memory/IDENTITY.md";
}
