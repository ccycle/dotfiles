{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.obsidianTodoAgent;
  home = "/Users/${config.system.primaryUser}";
  log = "${home}/Library/Logs/obsidian-todo-agent.log";
  disabledFlag = "${home}/.local/state/obsidian-todo-dispatch/disabled";
  domain = "${config.networking.hostName}.internal";
  siteUrl = "https://todo-agent.${domain}";
  oauth2ProxyPort = 4185;
  toggleHandlerPort = 4186;
  secretsFile = "secrets-${config.networking.hostName}.yaml";
in
{
  options.services.obsidianTodoAgent = {
    enable = mkEnableOption "daily headless dispatch of Kanban (dotfiles) Todo cards to AgentDrafts/ and plan-only herdr worktrees";

    repoDir = mkOption {
      type = types.str;
      description = "Dotfiles checkout the job runs git/herdr against (worktrees are created from it).";
    };

    model = mkOption {
      type = types.str;
      description = "Ollama model id used for slugs, drafts, and the opencode worker.";
    };
  };

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = config.services.llm-server.enable;
        message = "services.obsidianTodoAgent requires services.llm-server.enable = true — vault content must only go to the local LLM.";
      }
    ];

    # User agent: it needs this user's herdr socket, GUI session (to start
    # Obsidian for LiveSync), and opencode config.
    launchd.user.agents.obsidian-todo-agent = {
      serviceConfig = {
        StartCalendarInterval = [
          {
            Hour = 6;
            Minute = 0;
          }
        ];
        StandardOutPath = log;
        StandardErrorPath = log;
      };
      script = ''
        export PATH="/etc/profiles/per-user/${config.system.primaryUser}/bin:${pkgs.jq}/bin:${pkgs.curl}/bin:${pkgs.gawk}/bin:${pkgs.git}/bin:$PATH"
        export REPO_DIR=${escapeShellArg cfg.repoDir}
        export LLM_URL="http://127.0.0.1:${toString config.services.llm-server.port}"
        export MODEL=${escapeShellArg cfg.model}
        export DISABLED_FLAG=${escapeShellArg disabledFlag}
        exec ${pkgs.bash}/bin/bash ${./scan.sh}
      '';
    };

    launchd.user.agents.obsidian-todo-agent-toggle = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/tmp/obsidian-todo-agent-toggle.log";
        StandardErrorPath = "/var/tmp/obsidian-todo-agent-toggle.log";
      };
      script = ''
        exec ${pkgs.python3}/bin/python3 -I ${./toggle.py} ${toString toggleHandlerPort} ${escapeShellArg disabledFlag} ${./toggle.html}
      '';
    };

    environment.etc."caddy/sites/obsidian-todo-agent.caddy".text = ''
      ${siteUrl} {
        import internal_tls

        handle /oauth2/* {
          reverse_proxy 127.0.0.1:${toString oauth2ProxyPort} {
            header_up X-Real-IP {remote_host}
            header_up X-Forwarded-Uri {uri}
          }
        }

        handle {
          forward_auth 127.0.0.1:${toString oauth2ProxyPort} {
            uri /oauth2/auth
            header_up X-Real-IP {remote_host}
            @error status 401
            handle_response @error {
              redir * /oauth2/sign_in?rd={scheme}://{host}{uri}
            }
          }

          reverse_proxy 127.0.0.1:${toString toggleHandlerPort}
        }
      }
    '';

    services.pocket-id.oidcClients = [
      {
        name = "Todo Agent";
        clientId = "todo-agent";
        isPublic = false;
        pkceEnabled = false;
        callbackURLs = [ "${siteUrl}/oauth2/callback" ];
        logoutCallbackURLs = [ siteUrl ];
        secretFile = "modules/obsidian/todo-agent/${secretsFile}";
        secretKey = "todo_agent_oidc_client_secret";
      }
    ];

    sops.secrets.todo_agent_oidc_client_secret.sopsFile = ./${secretsFile};
    sops.secrets.todo_agent_oauth_cookie_secret.sopsFile = ./${secretsFile};

    launchd.daemons.obsidian-todo-agent-oauth2-proxy = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/log/obsidian-todo-agent-oauth2-proxy.log";
        StandardErrorPath = "/var/log/obsidian-todo-agent-oauth2-proxy.log";
      };
      script = ''
        exec ${pkgs.oauth2-proxy}/bin/oauth2-proxy \
          --provider=oidc \
          --oidc-issuer-url=https://auth.${domain} \
          --provider-ca-file=/var/lib/caddy/caddy/pki/authorities/${config.networking.hostName}/root.crt \
          --client-id=todo-agent \
          --client-secret-file=${config.sops.secrets.todo_agent_oidc_client_secret.path} \
          --redirect-url=${siteUrl}/oauth2/callback \
          --http-address=127.0.0.1:${toString oauth2ProxyPort} \
          --upstream=static://202 \
          --email-domain='*' \
          --insecure-oidc-allow-unverified-email=true \
          --set-xauthrequest=true \
          --pass-authorization-header=true \
          --reverse-proxy=true \
          --trusted-proxy-ip=127.0.0.1/32 \
          --cookie-secret-file=${config.sops.secrets.todo_agent_oauth_cookie_secret.path} \
          --cookie-secure=true \
          --cookie-csrf-per-request=false \
          --skip-provider-button=true \
          --provider-display-name="Pocket ID" \
          --whitelist-domain=todo-agent.${domain}
      '';
    };
  };
}
