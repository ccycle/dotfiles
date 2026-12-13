{ lib, ... }:

with lib;

{
  options.services.herdrGeminiMcp = {
    enable = mkEnableOption "herdr-gemini-mcp OAuth-protected Streamable HTTP MCP server";

    port = mkOption {
      type = types.port;
      description = "Loopback TCP port bound by herdr-gemini-mcp.";
    };

    publicBaseUrl = mkOption {
      type = types.str;
      description = "Public HTTPS base URL exposed via Tailscale Funnel (no trailing slash).";
    };

    enableShellTool = mkOption {
      type = types.bool;
      default = false;
      description = "Expose the Seatbelt-sandboxed run_readonly_shell and run_shell tools; when false both refuse every call.";
    };

    allowedWorkspaces = mkOption {
      type = types.attrsOf (
        types.submodule {
          options = {
            path = mkOption {
              type = types.str;
              description = "Absolute path to the allowed workspace root.";
            };
            verifyProfile = mkOption {
              type = types.enum [
                "cargo"
                "nix"
                "npm"
                "none"
              ];
              description = "Allowlisted verification command profile for apply_patch_and_verify.";
            };
          };
        }
      );
      description = "Allowed workspaces mapped by name to local path and verification profile.";
    };
  };
}
