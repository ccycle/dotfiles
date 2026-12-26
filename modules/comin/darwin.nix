{
  config,
  inputs,
  lib,
  pkgs,
  system,
  ...
}:

let
  cfg = config.services.comin;
  # Reuses the repo's existing SSH commit-signing trust root (modules/git/gitconfig,
  # modules/git/user/home.nix) rather than inventing a second one. comin
  # runs as a root launchd daemon, so it needs a system-readable copy of the
  # allowed_signers file - the home-manager-deployed ~/.config/git/allowed_signers
  # is scoped to the login user, not readable at system-activation time.
  signingKey = ../git/user/id_ed25519_signing.pub;
  agentSigningKey = ../agents/credentials/id_ed25519_agent.pub;
  cominPatched = inputs.comin.packages.${system}.comin.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [
      ./skip-activate-user.patch
      ./generation-gc-race.patch
    ];
  });
  cominLabel = config.launchd.daemons.comin.serviceConfig.Label;
  installedCominPlist = "/Library/LaunchDaemons/${cominLabel}.plist";
  reloadPendingMarker = "/var/run/comin-reload-pending";
in
{
  imports = [
    inputs.comin.darwinModules.comin
    ./health-gate/darwin.nix
  ];

  config = lib.mkIf cfg.enable {
    system.build.applications = lib.mkForce (
      pkgs.runCommand "system-applications-unmanaged-on-comin-hosts" { } "mkdir -p $out/Applications"
    );

    system.activationScripts.preActivation.text = ''
      if [ "$(readlink -f /nix/var/nix/profiles/system)" != "$systemConfig" ]; then
        ${config.nix.package}/bin/nix-env --profile /nix/var/nix/profiles/system --set "$systemConfig"
      fi
      ${pkgs.bash}/bin/bash ${./defer-reload.sh} '${cominLabel}' \
        '${config.system.build.launchd}/Library/LaunchDaemons/${cominLabel}.plist' \
        '${installedCominPlist}' '${reloadPendingMarker}'
    '';

    launchd.daemons.comin-reload.serviceConfig = {
      ProgramArguments = [
        "${pkgs.bash}/bin/bash"
        "${./reload.sh}"
        cominLabel
        installedCominPlist
        reloadPendingMarker
      ];
      RunAtLoad = false;
      KeepAlive = false;
      StandardErrorPath = "/var/log/comin-reload.log";
      StandardOutPath = "/var/log/comin-reload.log";
    };

    environment.etc."comin/allowed_signers".text =
      lib.concatMapStrings (key: ''ccycle713@gmail.com namespaces="git" ${builtins.readFile key}'')
        [
          signingKey
          agentSigningKey
        ];

    services.comin = {
      package = cominPatched;
      postDeploymentCommand = pkgs.writeShellScript "comin-post-deployment" ''
        exec /bin/launchctl kickstart system/${config.launchd.daemons.comin-reload.serviceConfig.Label}
      '';
      sshAllowedSignersPath = "/etc/comin/allowed_signers";
      grpc.unix_socket_group = "admin";

      # Loopback-bound, scraped by Prometheus via the same host-gateway
      # pattern as node-exporter/Caddy - see modules/monitoring/prometheus.yml.
      exporter.listen_address = "127.0.0.1";

      # Ordered: Forgejo first (LAN, low latency), GitHub as fallback so a
      # Forgejo outage - which this same repo also causes when it manages
      # Forgejo itself (see modules/forgejo/design.md) - doesn't strand
      # deploys. See modules/comin/design.md.
      # No auth: both repos are publicly readable, and comin sends Basic auth
      # whenever a token is set, so a wrong token turns a working anonymous
      # fetch into "authentication required".
      remotes = [
        {
          name = "forgejo";
          url = "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles.git";
        }
        {
          name = "github";
          url = "https://github.com/ccycle/dotfiles";
        }
      ];
    };
  };
}
