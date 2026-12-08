{ lib, ... }:

{
  options.services.branchPreview.enable = lib.mkEnableOption "wildcard vhosts https://<branch-slug>.<service>.<hostname>.internal that front per-worktree preview containers, gated by the static-reports oauth2-proxy session";
}
