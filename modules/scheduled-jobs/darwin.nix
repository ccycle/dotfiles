{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.scheduledJobs;
  user = config.system.primaryUser;
  flagDir = "/Users/${user}/.local/state/scheduled-jobs";
  domain = "${config.networking.hostName}.internal";
  siteUrl = "https://jobs.${domain}";
  oauth2ProxyPort = 4185;
  toggleHandlerPort = 4186;
  secretsFile = "secrets-${config.networking.hostName}.yaml";

  hmAgents = config.home-manager.users.${user}.launchd.agents or { };
  launchdScheduleOf =
    name:
    if config.launchd.daemons ? ${name} then
      config.launchd.daemons.${name}.serviceConfig
    else if config.launchd.user.agents ? ${name} then
      config.launchd.user.agents.${name}.serviceConfig
    else if hmAgents ? ${name} then
      hmAgents.${name}.config
    else
      { };
  isScheduled = sc: (sc.StartCalendarInterval or null) != null || (sc.StartInterval or null) != null;

  jobsJson = pkgs.writeText "scheduled-jobs.json" (
    builtins.toJSON (
      mapAttrsToList (
        name: job:
        let
          sc = launchdScheduleOf name;
        in
        {
          inherit name;
          inherit (job) description trigger;
          calendar = sc.StartCalendarInterval or null;
          interval = sc.StartInterval or null;
          choice =
            if job.choice == null then
              null
            else
              {
                inherit (job.choice) label default;
                options = map (o: { inherit (o) value label; }) job.choice.options;
              };
        }
      ) cfg.jobs
    )
  );
in
{
  options.services.scheduledJobs = {
    jobs = mkOption {
      description = ''
        Scheduled launchd jobs that can be paused from the page at https://jobs.<hostname>.internal.
        The attribute name is the job's launchd name (launchd.daemons,
        launchd.user.agents, or the primary user's home-manager
        launchd.agents). The owning module puts `guard` at the top of the
        job's script.
      '';
      default = { };
      type = types.attrsOf (
        types.submodule (
          { name, ... }:
          {
            options = {
              description = mkOption {
                type = types.str;
                description = "One line shown next to the toggle.";
              };
              trigger = mkOption {
                type = types.nullOr types.str;
                default = null;
                description = "What starts a job that has no launchd schedule, shown in place of the schedule. Null for a scheduled job.";
              };
              choice = mkOption {
                default = null;
                description = "Optional per-job single-choice setting persisted under flagDir and selectable from the web page.";
                type = types.nullOr (
                  types.submodule {
                    options = {
                      label = mkOption {
                        type = types.str;
                        description = "Short label shown for the selector.";
                      };
                      default = mkOption {
                        type = types.str;
                        description = "Default option value used when no state file exists or its value is no longer listed.";
                      };
                      options = mkOption {
                        type = types.listOf (
                          types.submodule {
                            options = {
                              value = mkOption {
                                type = types.str;
                                description = "Stable option identifier matching ^[a-z0-9-]+$.";
                              };
                              label = mkOption {
                                type = types.str;
                                description = "Human-readable label shown in the browser.";
                              };
                            };
                          }
                        );
                        description = "Allow-listed selectable options.";
                      };
                      stateFile = mkOption {
                        type = types.str;
                        readOnly = true;
                        default = "${flagDir}/${name}.choice";
                        description = "File holding the selected option value.";
                      };
                    };
                  }
                );
              };
              disabledFlag = mkOption {
                type = types.str;
                readOnly = true;
                default = "${flagDir}/${name}.disabled";
                description = "File whose existence pauses the job.";
              };
              guard = mkOption {
                type = types.str;
                readOnly = true;
                default = ''
                  if [ -e ${escapeShellArg "${flagDir}/${name}.disabled"} ]; then
                    echo "$(date -u +%FT%TZ) ${name}: paused (${flagDir}/${name}.disabled exists); skipping this run"
                    exit 0
                  fi
                '';
                description = "Shell snippet that exits 0 while the job is paused.";
              };
            };
          }
        )
      );
    };

    web.enable = mkEnableOption "the Pocket ID-gated page at https://jobs.<hostname>.internal that lists services.scheduledJobs.jobs and pauses or resumes each one";
  };

  config = mkMerge [
    {
      assertions = concatLists (
        mapAttrsToList (
          name: job:
          [
            {
              assertion = (job.trigger != null) != isScheduled (launchdScheduleOf name);
              message = "services.scheduledJobs.jobs.${name}: set trigger only when no launchd.daemons, launchd.user.agents, or home-manager launchd.agents entry named ${name} has StartCalendarInterval or StartInterval, and set it when none does.";
            }
          ]
          ++ optionals (job.choice != null) (
            let
              values = map (o: o.value) job.choice.options;
            in
            [
              {
                assertion = elem job.choice.default values;
                message = "services.scheduledJobs.jobs.${name}.choice.default (${job.choice.default}) must be one of choice.options values.";
              }
              {
                assertion = all (v: builtins.match "[a-z0-9-]+" v != null) values;
                message = "services.scheduledJobs.jobs.${name}.choice.options values must match ^[a-z0-9-]+$.";
              }
              {
                assertion = length (unique values) == length values;
                message = "services.scheduledJobs.jobs.${name}.choice.options values must be unique.";
              }
            ]
          )
        ) cfg.jobs
      );
    }

    (mkIf cfg.web.enable {
      networking.loopbackPorts = {
        scheduled-jobs-oauth2-proxy = oauth2ProxyPort;
        scheduled-jobs-toggle = toggleHandlerPort;
      };

      services.caddy.portalEntries = [
        {
          name = "Scheduled Jobs";
          url = siteUrl;
          descriptionJa = "定期実行ジョブの一時停止・再開・設定切り替え";
          descriptionEn = "Pause, resume, and configure scheduled jobs";
          logoSvg = builtins.readFile ./jobs-logo.svg;
          alwaysOn = true;
        }
      ];

      launchd.user.agents.scheduled-jobs-toggle = {
        serviceConfig = {
          KeepAlive = true;
          RunAtLoad = true;
          StandardOutPath = "/var/tmp/scheduled-jobs-toggle.log";
          StandardErrorPath = "/var/tmp/scheduled-jobs-toggle.log";
        };
        script = ''
          exec ${pkgs.python3}/bin/python3 -I ${./toggle.py} ${toString toggleHandlerPort} ${escapeShellArg flagDir} ${jobsJson} ${./toggle.html}
        '';
      };

      environment.etc."caddy/sites/scheduled-jobs.caddy".text = ''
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
          name = "Scheduled Jobs";
          clientId = "jobs";
          isPublic = false;
          pkceEnabled = false;
          callbackURLs = [ "${siteUrl}/oauth2/callback" ];
          logoutCallbackURLs = [ siteUrl ];
          secretFile = "modules/scheduled-jobs/${secretsFile}";
          secretKey = "jobs_oidc_client_secret";
        }
      ];

      sops.secrets.jobs_oidc_client_secret.sopsFile = ./${secretsFile};
      sops.secrets.jobs_oauth_cookie_secret.sopsFile = ./${secretsFile};

      launchd.daemons.scheduled-jobs-oauth2-proxy = {
        serviceConfig = {
          KeepAlive = true;
          RunAtLoad = true;
          StandardOutPath = "/var/log/scheduled-jobs-oauth2-proxy.log";
          StandardErrorPath = "/var/log/scheduled-jobs-oauth2-proxy.log";
        };
        script = ''
          exec ${pkgs.oauth2-proxy}/bin/oauth2-proxy \
            --provider=oidc \
            --oidc-issuer-url=https://auth.${domain} \
            --provider-ca-file=/var/lib/caddy/caddy/pki/authorities/${config.networking.hostName}/root.crt \
            --client-id=jobs \
            --client-secret-file=${config.sops.secrets.jobs_oidc_client_secret.path} \
            --redirect-url=${siteUrl}/oauth2/callback \
            --http-address=127.0.0.1:${toString oauth2ProxyPort} \
            --upstream=static://202 \
            --email-domain='*' \
            --insecure-oidc-allow-unverified-email=true \
            --set-xauthrequest=true \
            --pass-authorization-header=true \
            --reverse-proxy=true \
            --trusted-proxy-ip=127.0.0.1/32 \
            --cookie-secret-file=${config.sops.secrets.jobs_oauth_cookie_secret.path} \
            --cookie-secure=true \
            --cookie-csrf-per-request=false \
            --skip-provider-button=true \
            --provider-display-name="Pocket ID" \
            --whitelist-domain=jobs.${domain}
        '';
      };
    })
  ];
}
