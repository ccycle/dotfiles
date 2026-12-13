{
  config,
  herdrPackage,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.herdrGeminiMcp;
  home = "/Users/${config.system.primaryUser}";
  publicPort = builtins.match "https://[^/:]+:([0-9]+)" cfg.publicBaseUrl;
  pkg = pkgs.callPackage ./drv.nix { };
  allowedWorkspacesEnv = concatStringsSep "," (
    mapAttrsToList (name: ws: "${name}=${ws.path}") cfg.allowedWorkspaces
  );
  verifyProfilesEnv = concatStringsSep "," (
    mapAttrsToList (name: ws: "${name}=${ws.verifyProfile}") cfg.allowedWorkspaces
  );
in
{
  imports = [ ./options.nix ];

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = hasPrefix "https://" cfg.publicBaseUrl && !(hasSuffix "/" cfg.publicBaseUrl);
        message = "services.herdrGeminiMcp.publicBaseUrl must start with https:// and have no trailing slash.";
      }
      {
        assertion = !config.services.caddy.enable || (publicPort != null && head publicPort != "443");
        message = "services.herdrGeminiMcp.publicBaseUrl must name an explicit port other than 443 (e.g. :8443): Tailscale Funnel on 443 intercepts tailnet TLS on 443 and breaks every Caddy site on this host. Run `tailscale funnel --bg --https=<port> ${toString cfg.port}` with the same port.";
      }
      {
        assertion = cfg.allowedWorkspaces != { };
        message = "services.herdrGeminiMcp.allowedWorkspaces must declare at least one workspace.";
      }
    ];

    networking.loopbackPorts.herdr-gemini-mcp = cfg.port;

    sops.secrets.herdr_gemini_mcp_admin_secret = {
      sopsFile = ./secrets-${config.networking.hostName}.yaml;
      owner = config.system.primaryUser;
    };

    launchd.user.agents.herdr-gemini-mcp = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "${home}/Library/Logs/herdr-gemini-mcp.log";
        StandardErrorPath = "${home}/Library/Logs/herdr-gemini-mcp.log";
      };
      script = ''
        export PATH="${herdrPackage}/bin:${pkgs.jq}/bin:/etc/profiles/per-user/${config.system.primaryUser}/bin:${pkgs.git}/bin:${pkgs.ripgrep}/bin:${pkgs.cargo}/bin:$PATH"
        export PUBLIC_BASE_URL=${escapeShellArg cfg.publicBaseUrl}
        export MCP_BIND_ADDR="127.0.0.1:${toString cfg.port}"
        export MCP_ADMIN_SECRET_FILE=${escapeShellArg config.sops.secrets.herdr_gemini_mcp_admin_secret.path}
        export HOME=${escapeShellArg home}
        export MCP_ENABLE_SHELL_TOOL=${if cfg.enableShellTool then "1" else "0"}
        export MCP_STATE_PATH="${home}/.local/state/herdr-gemini-mcp/oauth-state.json"
        export MCP_SESSION_STORE_PATH="${home}/.local/state/herdr-gemini-mcp/mcp-sessions.json"
        export HERDR_ALLOWED_WORKSPACES=${escapeShellArg allowedWorkspacesEnv}
        export HERDR_VERIFY_PROFILES=${escapeShellArg verifyProfilesEnv}
        export HERDR_DISPATCH_SCRIPT="${home}/.claude/skills/herdr-worktree/scripts/dispatch.sh"
        export FORGEJO_SIGNING_READY_SCRIPT="${home}/.claude/skills/forgejo-create-pr/scripts/signing-ready.sh"
        exec ${pkg}/bin/herdr-gemini-mcp
      '';
    };
  };
}
