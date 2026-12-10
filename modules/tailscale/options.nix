{
  config,
  lib,
  pkgs,
  tailscalePackage,
  ...
}:

with lib;

let
  cfg = config.services.tailscale;
  waitForSecrets = import ../../utils/waitForSecrets.nix;
in
{
  options.services.tailscale.splitDns = {
    enable = mkEnableOption "Tailscale Split DNS auto-registration";
  };

  config = mkIf cfg.splitDns.enable {
    environment.etc."newsyslog.d/tailscale-split-dns.conf".text = ''
      # logfilename          [owner:group]  mode  count  size  when  flags
      /var/log/tailscale-split-dns.log      644   7      10240 *     GZ
    '';

    sops.secrets.tailscale_split_dns_oauth_client_id = {
      sopsFile = ./secrets.yaml;
    };

    sops.secrets.tailscale_split_dns_oauth_client_secret = {
      sopsFile = ./secrets.yaml;
    };

    sops.secrets.tailscale_tailnet = {
      sopsFile = ./secrets.yaml;
    };

    launchd.daemons.tailscale-split-dns = {
      serviceConfig = {
        RunAtLoad = true;
        KeepAlive = false;
        StandardOutPath = "/var/log/tailscale-split-dns.log";
        StandardErrorPath = "/var/log/tailscale-split-dns.log";
      };
      script = ''
        until TAILSCALE_IP=$(${tailscalePackage}/bin/tailscale ip -4 2>/dev/null) && [ -n "$TAILSCALE_IP" ]; do
          echo "Waiting for Tailscale..."
          sleep 2
        done

        ${waitForSecrets [
          config.sops.secrets.tailscale_split_dns_oauth_client_id.path
          config.sops.secrets.tailscale_split_dns_oauth_client_secret.path
          config.sops.secrets.tailscale_tailnet.path
        ]}

        DOMAIN="${config.networking.hostName}.internal"
        CLIENT_ID=$(cat ${config.sops.secrets.tailscale_split_dns_oauth_client_id.path})
        CLIENT_SECRET=$(cat ${config.sops.secrets.tailscale_split_dns_oauth_client_secret.path})
        TAILNET=$(cat ${config.sops.secrets.tailscale_tailnet.path})

        echo "Registering Split DNS: $DOMAIN -> $TAILSCALE_IP"

        TOKEN_RESPONSE=$(${pkgs.curl}/bin/curl -s -w '\n%{http_code}' \
          -d "client_id=$CLIENT_ID" -d "client_secret=$CLIENT_SECRET" \
          -d "grant_type=client_credentials" \
          "https://api.tailscale.com/api/v2/oauth/token" || true)
        TOKEN_STATUS=$(printf '%s' "$TOKEN_RESPONSE" | tail -n1)
        if [ "$TOKEN_STATUS" = 401 ] || [ "$TOKEN_STATUS" = 403 ] || [ "$TOKEN_STATUS" = 400 ]; then
          echo "ERROR: Tailscale OAuth token endpoint rejected the client (HTTP $TOKEN_STATUS); replace tailscale_split_dns_oauth_client_id and tailscale_split_dns_oauth_client_secret in modules/tailscale/secrets.yaml"
          exit 1
        fi
        ACCESS_TOKEN=$(printf '%s' "$TOKEN_RESPONSE" | sed '$d' | ${pkgs.jq}/bin/jq -r '.access_token // empty')
        if [ -z "$ACCESS_TOKEN" ]; then
          echo "ERROR: Tailscale OAuth token request returned no access token (HTTP $TOKEN_STATUS)"
          exit 1
        fi

        MAX_RETRIES=5
        RETRY_DELAY=5
        for i in $(seq 1 $MAX_RETRIES); do
          STATUS=$(${pkgs.curl}/bin/curl -s -o /dev/null -w "%{http_code}" -X PATCH \
            "https://api.tailscale.com/api/v2/tailnet/$TAILNET/dns/split-dns" \
            -H "Authorization: Bearer $ACCESS_TOKEN" \
            -H "Content-Type: application/json" \
            -d "{\"$DOMAIN\": [\"$TAILSCALE_IP\"]}" || true)
          if [ "$STATUS" = 200 ]; then
            echo "Split DNS registered: $DOMAIN -> $TAILSCALE_IP"
            exit 0
          fi
          if [ "$STATUS" = 401 ] || [ "$STATUS" = 403 ]; then
            echo "ERROR: Tailscale API rejected the access token (HTTP $STATUS); the OAuth client needs the dns scope with write access, see tailscale_split_dns_oauth_client_id and tailscale_split_dns_oauth_client_secret in modules/tailscale/secrets.yaml"
            exit 1
          fi
          echo "Split DNS registration failed with HTTP $STATUS (attempt $i/$MAX_RETRIES), retrying in ''${RETRY_DELAY}s..."
          sleep $RETRY_DELAY
          RETRY_DELAY=$((RETRY_DELAY * 2))
        done
        echo "ERROR: Split DNS registration failed after $MAX_RETRIES attempts"
        exit 1
      '';
    };
  };
}
