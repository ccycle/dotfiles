{ config, lib, ... }:

let
  cfg = config.services.branchPreview;
  domain = "${config.networking.hostName}.internal";
  routerPort = lib.toInt (lib.fileContents ./router-port);
  gatePort = config.services.staticReports.oauth2ProxyPort;
  serviceNames = lib.attrNames (builtins.fromJSON (builtins.readFile ./services.json));

  vhost = service: ''
    *.${service}.${domain} {
      import internal_tls

      handle /oauth2/* {
        reverse_proxy 127.0.0.1:${toString gatePort} {
          header_up X-Real-IP {remote_host}
          header_up X-Forwarded-Uri {uri}
        }
      }

      handle {
        forward_auth 127.0.0.1:${toString gatePort} {
          uri /oauth2/auth
          header_up X-Real-IP {remote_host}
          @error status 401
          handle_response @error {
            redir * /oauth2/sign_in?rd={scheme}://{host}{uri}
          }
        }

        reverse_proxy 127.0.0.1:${toString routerPort}
      }
    }
  '';
in
{
  imports = [ ./options.nix ];

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = config.services.staticReports.enable;
        message = "services.branchPreview reuses the oauth2-proxy session of services.staticReports; set services.staticReports.enable = true on this host.";
      }
    ];

    networking.loopbackPorts.branch-preview-router = routerPort;

    environment.etc."caddy/sites/branch-preview.caddy".text =
      lib.concatMapStringsSep "\n" vhost
        serviceNames;
  };
}
