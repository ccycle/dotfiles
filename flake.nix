{
  # Main system configuration flake.
  #
  # NOTE: If this is a fresh installation, switch to the `bootstrap`
  # profile first to provision access tokens and base settings without
  # triggering service/package builds:
  #
  #   .agents/skills/darwin-rebuild/scripts/darwin-rebuild.sh bootstrap
  #
  # Then switch to the full configuration for the host.
  inputs = {
    apple-container-pkg.flake = false;
    apple-container-pkg.url = "https://github.com/apple/container/releases/download/1.4.1/container-1.4.1-installer-signed.pkg";
    attic.url = "github:zhaofengli/attic";
    brew-nix.url = "github:BatteredBunny/brew-nix";
    comin.url = "github:nlewo/comin";
    nix-claude-code.url = "github:ryoppippi/nix-claude-code";
    devx.url = "github:input-output-hk/devx";
    flake-parts.inputs.nixpkgs-lib.follows = "nixpkgs";
    flake-parts.url = "github:hercules-ci/flake-parts";
    fresh.url = "github:sinelaw/fresh/v0.4.4";
    fresh.inputs.nixpkgs.follows = "nixpkgs";
    ghc-wasm-meta.url = "gitlab:haskell-wasm/ghc-wasm-meta?host=gitlab.haskell.org";
    ghcup.flake = false;
    ghcup.url = "github:haskell/ghcup-hs";
    ghq-migrator.flake = false;
    ghq-migrator.url = "github:astj/ghq-migrator";
    haskellNix.url = "github:input-output-hk/haskell.nix";
    gitui.url = "github:extrawurst/gitui";
    gitui.flake = false;
    gcx.url = "github:grafana/gcx";
    gcx.flake = false;
    gwq.url = "github:d-kuro/gwq";
    gwq.flake = false;
    herdr.url = "github:herdrdev/herdr-nix";
    herdr.inputs.nixpkgs.follows = "nixpkgs";
    home-manager.inputs.nixpkgs.follows = "nixpkgs";
    home-manager.url = "github:nix-community/home-manager/release-26.05";
    hunk.url = "github:modem-dev/hunk";
    hunk.inputs.nixpkgs.follows = "nixpkgs";
    kiac-release.flake = false;
    kiac-release.url = "https://github.com/saiyam1814/kiac/releases/download/v0.8.2/kiac_0.8.2_darwin_arm64.tar.gz";
    nix-darwin.inputs.nixpkgs.follows = "nixpkgs";
    nix-darwin.url = "github:nix-darwin/nix-darwin/nix-darwin-26.05";
    nixpkgs-2211.url = "github:nixos/nixpkgs/22.11";
    nixpkgs-2305.url = "github:nixos/nixpkgs/23.05";
    nixpkgs-2311.url = "github:nixos/nixpkgs/23.11";
    nixpkgs-2405.url = "github:NixOS/nixpkgs/24.05";
    nixpkgs-2411.url = "github:NixOS/nixpkgs/24.11";
    nixpkgs-2505.url = "github:NixOS/nixpkgs/25.05";
    nixpkgs-2511.url = "github:NixOS/nixpkgs/25.11";
    nixpkgs-2605.url = "github:NixOS/nixpkgs/26.05";
    # Pinned independently of the main `nixpkgs` input so bumping it (to
    # keep playwright-driver's bundled Chromium in lockstep with
    # modules/opencloud/tests/e2e/package.json's @playwright/test version) never needs to
    # wait on, or ride along with, an unrelated main nixpkgs bump.
    # See modules/opencloud/tests/e2e/design.md.
    nixpkgs-playwright.url = "github:nixos/nixpkgs/26.05";
    nixpkgs-unstable.url = "github:nixos/nixpkgs/nixpkgs-unstable";
    nixpkgs.url = "github:nixos/nixpkgs/nixos-26.05";
    ghostty.url = "github:ghostty-org/ghostty";
    # opencode.url = "github:anomalyco/opencode/dev";
    pi.url = "github:lukasl-dev/pi.nix";
    stylix.url = "github:nix-community/stylix/release-26.05";
    tailscale.url = "github:tailscale/tailscale/v1.92.5";
    treefmt-nix.inputs.nixpkgs.follows = "nixpkgs";
    treefmt-nix.url = "github:numtide/treefmt-nix";
    pip2nix.url = "github:nix-community/pip2nix";
    pyzotero-cli.flake = false;
    pyzotero-cli.url = "github:chriscarrollsmith/pyzotero-cli";
    serena.url = "github:oraios/serena";
    sops-nix.url = "github:Mic92/sops-nix";
    uv2nix.inputs.nixpkgs.follows = "nixpkgs";
    uv2nix.url = "github:pyproject-nix/uv2nix";
    worktrunk.url = "github:max-sixty/worktrunk";
    worktrunk.inputs.nixpkgs.follows = "nixpkgs";

    yazi-plugins.flake = false;
    yazi-plugins.url = "github:yazi-rs/plugins";

    deploy-rs.url = "github:serokell/deploy-rs";
  };

  outputs =
    inputs@{
      flake-parts,
      nix-darwin,
      treefmt-nix,
      ...
    }:
    let
      darwinSystems = [
        "aarch64-darwin"
        "x86_64-darwin"
      ];
      linuxSystems = [
        "aarch64-linux"
        "x86_64-linux"
      ];
      allSystems = darwinSystems ++ linuxSystems;

      forAllSystems = inputs.nixpkgs.lib.genAttrs allSystems;
      forDarwinSystems = inputs.nixpkgs.lib.genAttrs darwinSystems;

      # Only pass `inputs` itself and explicit derived values — do not spread inputs.
      # All profiles share the same anonymous username (comin's pure evaluation
      # cannot see .local/* overrides, and every machine is being migrated to
      # "ccycle" — see modules/comin/design.md).
      mkSpecialArgs =
        system:
        let
          mkPkgs = input: input.legacyPackages.${system};
        in
        {
          inherit inputs;
          inherit system;
          username = "ccycle";
          homeDirectory = "/Users/ccycle";
          tailscalePackage = inputs.tailscale.packages.${system}.tailscale;
          gituiPackage = inputs.nixpkgs.legacyPackages.${system}.callPackage ./modules/gitui/drv.nix {
            src = inputs.gitui;
          };
          herdrPackage = inputs.herdr.packages.${system}.default;
          hunkPackage = inputs.hunk.packages.${system}.default;
          piPackage = inputs.pi.packages.${system}.coding-agent;
          pkgs-2211 = mkPkgs inputs.nixpkgs-2211;
          pkgs-2305 = mkPkgs inputs.nixpkgs-2305;
          pkgs-2311 = mkPkgs inputs.nixpkgs-2311;
          pkgs-2405 = mkPkgs inputs.nixpkgs-2405;
          pkgs-2411 = mkPkgs inputs.nixpkgs-2411;
          pkgs-2505 = mkPkgs inputs.nixpkgs-2505;
          pkgs-2511 = mkPkgs inputs.nixpkgs-2511;
          pkgs-2605 = mkPkgs inputs.nixpkgs-2605;
          pkgs-unstable = mkPkgs inputs.nixpkgs-unstable;
          freshPackage = inputs.fresh.packages.${system}.default;
          worktrunkPackage = inputs.worktrunk.packages.${system}.default;
          pyzoteroCliPackage =
            inputs.nixpkgs.legacyPackages.${system}.python3Packages.callPackage
              ./modules/python/pyzotero-cli/drv.nix
              { src = inputs.pyzotero-cli; };
        };

      personalHomeProfile =
        { username, config, ... }:
        {
          home-manager.users.${username}.custom = {
            profile = "personal";
            herdr.top = {
              dir = inputs.nixpkgs.lib.mkDefault config.custom.dotfiles.dir;
              agentKind = inputs.nixpkgs.lib.mkDefault "claude";
            };
          };
        };
    in
    flake-parts.lib.mkFlake { inherit inputs; } (
      top@{ self, ... }:
      {
        systems = allSystems;

        imports = [
          inputs.treefmt-nix.flakeModule
        ];

        perSystem =
          { pkgs, ... }:
          {
            treefmt = {
              projectRootFile = "flake.nix";
              programs = {
                nixfmt.enable = true;
                oxfmt.enable = true;
                shfmt.enable = true;
                taplo.enable = true;
              };
            };
          };

        flake = {
          packages = forAllSystems (system: {
            gwq = inputs.nixpkgs.legacyPackages.${system}.callPackage ./modules/git/gwq/drv.nix {
              src = inputs.gwq;
            };
            gcx = inputs.nixpkgs.legacyPackages.${system}.callPackage ./modules/grafana/drv.nix {
              src = inputs.gcx;
            };
            gitui = inputs.nixpkgs.legacyPackages.${system}.callPackage ./modules/gitui/drv.nix {
              src = inputs.gitui;
            };
            pyzotero-cli =
              inputs.nixpkgs.legacyPackages.${system}.python3Packages.callPackage
                ./modules/python/pyzotero-cli/drv.nix
                {
                  src = inputs.pyzotero-cli;
                };
            caddyConfig =
              let
                caddyModule = import ./modules/caddy/config.nix {
                  inherit inputs system;
                  config = {
                    networking.hostName = "mac-mini-m4-pro";
                    services.caddy.enable = true;
                    services.caddy.portalEntries = [ ];
                    services.atticd.enable = false;
                  };
                  lib = inputs.nixpkgs.lib;
                  pkgs = inputs.nixpkgs.legacyPackages.${system};
                };
              in
              caddyModule.caddyConfig;
          });

          devShells = forAllSystems (
            system:
            {
              default = inputs.nixpkgs.legacyPackages.${system}.mkShell {
                packages = [
                  inputs.nixpkgs.legacyPackages.${system}.nix-update
                ];
              };
              e2e = inputs.nixpkgs.legacyPackages.${system}.mkShell {
                packages = [
                  inputs.nixpkgs.legacyPackages.${system}.nodejs
                  inputs.nixpkgs.legacyPackages.${system}.oauth2-proxy
                  inputs.nixpkgs.legacyPackages.${system}.caddy
                ];
                shellHook = ''
                  export PLAYWRIGHT_BROWSERS_PATH=${
                    inputs.nixpkgs-playwright.legacyPackages.${system}.playwright-driver.browsers
                  }
                  export PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1
                  export PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=true
                '';
              };
              cli-shortcut-snapshot = inputs.nixpkgs.legacyPackages.${system}.mkShell {
                packages = [
                  # Pulls in ttyd + ffmpeg as its own runtime deps - no need to
                  # list them separately.
                  inputs.nixpkgs.legacyPackages.${system}.vhs
                ];
              };
            }
            # pinentry_mac is darwin-only; evaluating it on Linux fails CI's flake check.
            // inputs.nixpkgs.lib.optionalAttrs (builtins.elem system darwinSystems) {
              secrets = inputs.nixpkgs.legacyPackages.${system}.mkShell {
                packages = with inputs.nixpkgs.legacyPackages.${system}; [
                  rbw
                  pinentry_mac
                ];
                shellHook = ''
                  # Configure pinentry if not set
                  if ! rbw config show | grep -q "pinentry"; then
                    rbw config set pinentry "${inputs.nixpkgs.legacyPackages.${system}.pinentry_mac}/bin/pinentry-mac"
                  fi
                  echo "Bitwarden shell ready. Run 'rbw login' to authenticate."
                '';
              };
            }
          );

          homeManagerModules.default =
            { ... }:
            {
              imports = [
                ./home.nix
                inputs.sops-nix.homeManagerModules.sops
              ];
            };
          darwinModules.base =
            { ... }:
            {
              imports = [
                ./darwin.nix
              ];
            };
          darwinConfigurations = {
            # Config-only base: the shared module set (./darwin.nix) with no
            # host profile, so every host-toggled service stays at its
            # default (off). Use for settings-only switches that must not
            # trigger service/package builds:
            #   .agents/skills/darwin-rebuild/scripts/darwin-rebuild.sh bootstrap
            bootstrap = forDarwinSystems (
              system:
              inputs.nix-darwin.lib.darwinSystem {
                modules = [
                  ./darwin.nix
                  personalHomeProfile
                  { custom.attic.useHomeCache = false; }
                ];
                specialArgs = mkSpecialArgs system;
              }
            );
            "macbook-air-m1" = inputs.nix-darwin.lib.darwinSystem {
              system = "aarch64-darwin";
              modules = [
                ./darwin.nix
                personalHomeProfile
                ./modules/macbook-air-m1/darwin.nix
              ];
              specialArgs = mkSpecialArgs "aarch64-darwin";
            };
            "mac-mini-m4" = inputs.nix-darwin.lib.darwinSystem {
              system = "aarch64-darwin";
              modules = [
                ./darwin.nix
                personalHomeProfile
                ./modules/mac-mini-m4/darwin.nix
              ];
              specialArgs = mkSpecialArgs "aarch64-darwin";
            };
            "mac-mini-m4-pro" = inputs.nix-darwin.lib.darwinSystem {
              system = "aarch64-darwin";
              modules = [
                ./darwin.nix
                personalHomeProfile
                ./modules/mac-mini-m4-pro/darwin.nix
              ];
              specialArgs = mkSpecialArgs "aarch64-darwin";
            };
          };

          apps = forDarwinSystems (system: {
            darwin-rebuild = {
              type = "app";
              program = "${nix-darwin.packages.${system}.darwin-rebuild}/bin/darwin-rebuild";
            };
          });

          extraSpecialArgs = forAllSystems (system: mkSpecialArgs system);

          homeConfigurations = {
            private = forAllSystems (
              system:
              inputs.home-manager.lib.homeManagerConfiguration {
                pkgs = inputs.nixpkgs.legacyPackages.${system};
                modules = [
                  ./home.nix
                  inputs.sops-nix.homeManagerModules.sops
                  { custom.profile = "personal"; }
                ];
                extraSpecialArgs = mkSpecialArgs system;
              }
            );
          };

          deploy = {
            nodes.caddy = {
              hostname = "localhost";
              profiles.system = {
                user = "root";
                path = inputs.deploy-rs.lib.aarch64-darwin.activate.custom (
                  inputs.nixpkgs.legacyPackages.aarch64-darwin.writeShellScript "deploy-caddy" ''
                    #!/bin/bash
                    set -euo pipefail

                    # Deploy Caddy config files from Nix store
                    echo "Deploying Caddy configuration..."
                    mkdir -p /etc/caddy/sites

                    # Get the Caddy config from the flake
                    CADDY_CONFIG=$(nix build --no-link --print-out-paths .#caddyConfig 2>/dev/null || echo "")
                    if [ -z "$CADDY_CONFIG" ]; then
                      echo "Error: Could not build Caddy config"
                      exit 1
                    fi

                    cp "$CADDY_CONFIG/etc/caddy/Caddyfile" /etc/caddy/Caddyfile
                    cp "$CADDY_CONFIG/etc/caddy/sites/"* /etc/caddy/sites/

                    # Restart Caddy via launchctl
                    echo "Restarting Caddy..."
                    launchctl kickstart -k system/com.github.caddy.caddy 2>/dev/null || \
                      launchctl kickstart -k gui/$(id -u)/com.github.caddy.caddy 2>/dev/null || \
                      echo "Warning: Could not restart Caddy via launchctl"

                    echo "Caddy deployment complete."
                  ''
                );
              };
            };
          };

          checks = inputs.nixpkgs.lib.genAttrs [ "aarch64-darwin" ] (
            system: inputs.deploy-rs.lib.${system}.deployChecks top.self.deploy
          );

        };
      }
    );
}
