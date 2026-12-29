{
  config,
  lib,
  piPackage,
  pkgs,
  ...
}:

let
  catalog = builtins.fromJSON (builtins.readFile ../llm-server/catalog.json);

  # oMLX's OpenAI-compatible endpoint takes `reasoning_effort` (including
  # "none" to turn thinking off), which is pi's default thinkingFormat, so
  # thinking needs no per-model chat-template kwargs.
  omlxCompat = {
    supportsStore = false;
    supportsDeveloperRole = false;
    supportsReasoningEffort = true;
    supportsUsageInStreaming = true;
    supportsStrictMode = false;
    maxTokensField = "max_tokens";
  };

  # apiKey is a dummy: oMLX does not authenticate on loopback, but pi only lists
  # models whose provider has an API key configured.
  modelsJson = {
    providers.${catalog.provider.id} = {
      name = catalog.provider.name;
      baseUrl = catalog.provider.baseURL;
      api = "openai-completions";
      apiKey = "none";
      compat = omlxCompat;
      models = lib.mapAttrsToList (id: m: {
        inherit id;
        name = m.name;
        reasoning = m.thinking or false;
        contextWindow = m.contextLength;
        maxTokens = m.contextLength;
        input = [ "text" ];
        cost = {
          input = 0;
          output = 0;
          cacheRead = 0;
          cacheWrite = 0;
        };
      }) catalog.models;
    };
  };
in
{
  # See ./design.md for why pi is packaged via the pi.nix flake rather than
  # buildNpmPackage/importNpmLock in modules/nodejs/node-tools. Config files
  # are symlinked directly (see modules/agents/rules/home.nix) rather than going
  # through pi.nix's programs.pi.coding-agent home-manager module.
  #
  # Only bin/pi is added to the profile, not piPackage itself: piPackage's
  # lib/node_modules vendors its own zod, at the same path modules/openclaw
  # uses for its own (different) zod, so merging both into the shared
  # profile via buildEnv fails with a file collision. bin/pi is a
  # makeWrapper script with NODE_PATH baked in as an absolute store path, so
  # it doesn't need lib/ present in the profile to run correctly.
  home.packages = [
    (pkgs.runCommand "pi-coding-agent-bin" { } ''
      mkdir -p $out/bin
      ln -s ${piPackage}/bin/pi $out/bin/pi
    '')
  ];

  # Point pi at the self-hosted oMLX server. See design.md for why
  # models.json is the one declarative pi config file that's safe to own.
  home.file."${config.home.homeDirectory}/.pi/agent/models.json".text = builtins.toJSON modelsJson;

  home.file."${config.home.homeDirectory}/.pi/agent/extensions/herdr-guards.ts".source =
    ./herdr-guards.ts;

  home.activation.piSettings = lib.hm.dag.entryAfter [ "linkGeneration" ] ''
    PATH="${pkgs.jq}/bin:$PATH" ${pkgs.bash}/bin/bash ${./merge-settings.sh} \
      ${./settings.json} "$HOME/.pi/agent/settings.json"
  '';
}
