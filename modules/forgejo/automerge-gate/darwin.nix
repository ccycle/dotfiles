{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.automergeGate;
  enforce = cfg.mode == "enforce";
  botName = "automerge-bot";
  logFile = "/var/log/automerge-gate.log";
  nodeExporterTextfileDir = "/var/lib/node-exporter-textfile";

  gate = pkgs.writeShellScriptBin "automerge-gate" ''
    export PATH=${
      makeBinPath [
        pkgs.bash
        pkgs.git
        pkgs.jq
        pkgs.curl
        pkgs.openssh
        pkgs.coreutils
        pkgs.gawk
        pkgs.gnugrep
      ]
    }
    export MODE=${cfg.mode}
    export FORGEJO_URL=${escapeShellArg cfg.forgejoUrl}
    export REPO=${escapeShellArg cfg.repo}
    export BASE_BRANCH=${escapeShellArg cfg.baseBranch}
    export REQUIRED_CONTEXTS=${escapeShellArg (concatStringsSep "\n" cfg.requiredContexts)}
    export WORKDIR=/var/lib/automerge-gate
    export CLASSIFY_PR=${./classify-pr.sh}
    export ALLOWED_SIGNERS=${escapeShellArg (toString config.services.comin.sshAllowedSignersPath)}
    export TEXTFILE_DIR=${nodeExporterTextfileDir}
    ${optionalString (cfg.llmHook != null) "export AUTOMERGE_LLM_HOOK=${cfg.llmHook}"}
    ${optionalString enforce ''
      export SIGNING_KEY=${config.sops.secrets.automerge_bot_signing_key.path}
      export TOKEN_FILE=${config.sops.secrets.automerge_bot_forgejo_token.path}
      export BOT_NAME=${botName}
      export BOT_EMAIL=${escapeShellArg (toString cfg.botEmail)}
    ''}
    exec ${pkgs.bash}/bin/bash ${./automerge-gate.sh} "$@"
  '';
in
{
  imports = [
    ./options.nix
  ];

  config = mkIf cfg.enable (mkMerge [
    {
      assertions = [
        {
          assertion = config.services.comin.enable;
          message = "services.automergeGate requires services.comin.enable: it only merges commits that verify against comin's allowed_signers.";
        }
        {
          assertion = config.services.monitoring.enable;
          message = "services.automergeGate requires services.monitoring.enable: it writes its decision counter to the node-exporter textfile directory.";
        }
      ];

      environment.systemPackages = [ gate ];

      environment.etc."newsyslog.d/automerge-gate.conf".text = ''
        # logfilename          [owner:group]  mode  count  size  when  flags
        ${logFile}  root:wheel  644  7  10240  *  GZ
      '';

      services.scheduledJobs.jobs.automerge-gate.description =
        "CI が通った Lane A の PR を main に fast-forward する";

      launchd.daemons.automerge-gate = {
        serviceConfig = {
          RunAtLoad = true;
          StartInterval = cfg.interval;
          StandardOutPath = logFile;
          StandardErrorPath = logFile;
        };
        script = ''
          ${config.services.scheduledJobs.jobs.automerge-gate.guard}
          exec ${gate}/bin/automerge-gate run
        '';
      };
    }

    (mkIf enforce {
      assertions = [
        {
          assertion = cfg.botEmail != null;
          message = "services.automergeGate.botEmail must be set in enforce mode: it is the committer identity Forgejo checks bot signatures against.";
        }
        {
          assertion = builtins.pathExists ./secrets.yaml;
          message = "services.automergeGate enforce mode needs modules/forgejo/automerge-gate/secrets.yaml; follow the bootstrap in modules/forgejo/automerge-gate/design.md.";
        }
        {
          assertion = !(hasInfix "NOPASSWD" config.security.sudo.extraConfig);
          message = "services.automergeGate enforce mode refuses to run while security.sudo.extraConfig grants NOPASSWD rules: passwordless sudo launchctl/nix/darwin-rebuild gives coding agents root, and root can read the bot signing key. See modules/forgejo/automerge-gate/design.md.";
        }
      ];

      sops.secrets.automerge_bot_signing_key.sopsFile = ./secrets.yaml;
      sops.secrets.automerge_bot_forgejo_token.sopsFile = ./secrets.yaml;
    })
  ]);
}
