{
  config,
  lib,
  username,
  ...
}:

{
  networking.hostName = "mac-mini-m4-pro";

  # No local GUI session ever available (see modules/pinentry/darwin.nix).
  custom.pinentry.headless = true;

  custom.dotfiles.dir = lib.mkDefault "/Users/ccycle/repositories/github.com/ccycle/dotfiles";
  custom.storage.volumes = lib.mkDefault {
    forgejo = "/Volumes/WD_BLACK_SN850X_TB5";
    immich = "/Volumes/WD_BLACK_SN850X_TB5";
    llm-server = "/Users/ccycle/Library/Caches/omlx-models";
    monitoring = "/Volumes/WD_BLACK_SN850X_TB5";
    navidrome = "/Volumes/WD_BLACK_SN850X_TB5";
    opencloud = "/Volumes/WD_BLACK_SN850X_TB5";
    restic-backup = "/Volumes/WD_BLACK_SN850X_TB5";
  };
  services.comin.enable = true;
  services.comin.healthGate = {
    enable = true;
    mode = "dry-run";
    soakSeconds = 900;
  };
  custom.power.startUpOnPowerConnect.enable = true;
  power.sleep.computer = "never";

  system.defaults = {
    NSGlobalDomain."com.apple.trackpad.scaling" = 2.0;
    trackpad = {
      ActuationStrength = 0;
      TrackpadThreeFingerHorizSwipeGesture = 0;
      TrackpadThreeFingerVertSwipeGesture = 0;
      TrackpadFourFingerHorizSwipeGesture = 2;
      TrackpadFourFingerVertSwipeGesture = 2;
    };
    finder.FXPreferredViewStyle = "clmv";
    WindowManager = {
      EnableTilingByEdgeDrag = false;
      EnableTopTilingByEdgeDrag = false;
      EnableTilingOptionAccelerator = false;
      EnableTiledWindowMargins = false;
      HideDesktop = true;
    };
    SoftwareUpdate.AutomaticallyInstallMacOSUpdates = true;
    CustomSystemPreferences."/Library/Preferences/com.apple.SoftwareUpdate" = {
      AutomaticCheckEnabled = true;
      AutomaticDownload = true;
      CriticalUpdateInstall = true;
      ConfigDataInstall = true;
    };
    CustomSystemPreferences."/Library/Preferences/com.apple.commerce".AutoUpdate = true;
    CustomUserPreferences."com.apple.Terminal" = {
      "Default Window Settings" = "Clear Dark";
      "Startup Window Settings" = "Clear Dark";
    };
  };
  custom.attic.useHomeCache = true;
  home-manager.users.${username} = {
    obsidian = {
      enable = true;
      vaults = [ "/Users/ccycle/Obsidian/zettelkasten" ];
    };
    custom.herdr.ntfyTrigger = {
      enable = true;
      serverUrl = "https://ntfy.${config.services.monitoring.notify.ntfyHost}.internal";
      topic = config.services.monitoring.notify.topic;
      localHost = config.networking.hostName;
      peerHosts = config.services.monitoring.federate.hosts;
      dedupeSeconds = 24 * 60 * 60;
    };
    custom.herdr.sidePanel = {
      enable = true;
      port = 7681;
    };
  };

  services.altserver.enable = true;
  services.tailscale.splitDns.enable = true;
  services.opencloud.enable = true;
  # Self-built image with services/unzip (server-side extraction) and related
  # fixes not yet upstream - see modules/opencloud/build-backend-image.sh.
  services.opencloud.image = "opencloud-unzip-server:latest";
  services.caddy.enable = true;
  custom.dnsmasq.enable = true;
  custom.pf = {
    enable = true;
    tailscaleUdpPort = 41641;
    hostVmSubnets = [
      "192.168.64.0/24"
      "192.168.138.0/23"
    ];
    lanTcpAllow = [
      {
        source = "192.168.10.0/24";
        port = 22;
      }
    ];
  };
  services.immich.enable = true;
  custom.kiac.enable = true;
  # The LAN router, same resolver the host itself uses (scutil --dns).
  custom.kiac.dnsServers = [ "192.168.10.1" ];
  services.monitoring.enable = true;
  services.monitoring.notify.ntfyHost = "mac-mini-m4-pro";
  services.monitoring.notify.topic = "alerts";
  services.ntfy.enable = true;
  services.monitoring.federate.hosts = [ "mac-mini-m4" ];
  # Dormant: superseded by Forgejo (modules/forgejo) for git hosting. Kept
  # in place rather than deleted until the Forgejo evaluation gate passes -
  # CI running on real hardware, branch protection active, and backup/
  # restore proven, all on dotfiles - at which point this module is
  # removed. See modules/forgejo/design.md for the staged migration plan.
  services.gitlab.enable = false;
  services.pocket-id.enable = true;
  services.forgejo.enable = true;
  services.navidrome.enable = true;
  services.forgejo.pushMirrors = [
    {
      owner = "ccycle";
      repo = "dotfiles";
      remoteUrl = "https://github.com/ccycle/dotfiles.git";
    }
  ];
  services.forgejo.runnerEnable = true;
  services.forgejo.runnerCapacity = 8;
  services.forgejo.backupEnable = true;
  # Branch protection is managed via the Forgejo GUI (repo Settings >
  # Branches), not services.forgejo.branchProtections - required check
  # contexts live with the workflows that report them.
  # Merge styles are also GUI-managed (repo Settings > Repository): only
  # fast-forward is allowed, because Forgejo's server-side rebase drops
  # commit signatures and comin refuses unsigned commits.
  # main also has "Require signed commits", which only passes while
  # modules/agents/credentials/id_ed25519_agent.pub stays added and verified
  # on the ccycle Forgejo account. The PR "Update branch" button and the web editor create
  # unsigned commits (no server signing key), so rebase locally instead.
  services.llm-server = {
    enable = true;
    basePath = "/Users/ccycle/Library/Caches/omlx-home";
    kvCacheDir = "/Users/ccycle/Library/Caches/omlx-kv-cache";
    kvCacheDiskSize = "64GB";
    hotCacheMaxSize = "4GB";
    maxConcurrentRequests = 2;
    # --memory-guard safe computed a 32.5 GB ceiling on this 64 GB host (below
    # Qwen4's ~33.5 GiB weights), while --memory-guard off allowed concurrent
    # long-context prefills to starve host RAM and freeze the machine. A 44 GB
    # custom ceiling sits 4 GiB below iogpu.wired_limit_mb (48 GiB) so oMLX
    # throttles/requeues before macOS hits swap or Metal OOM.
    memoryGuardGb = 44;
    chunkedPrefill = true;
    concurrentPriority = "prefill";
  };
  custom.gpuWiredLimit = {
    enable = true;
    reservedMB = 16384;
  };
  services.zoteroKeepalive.enable = true;
  services.pi-web.enable = true;

  services.atticd.enable = true;
  services.staticReports.enable = true;
  services.branchPreview.enable = true;

  services.tokenUsage = {
    enable = true;
    subscriptionUsdPerMonth = {
      claude-code = 20;
      agy = 19.99;
    };
  };
  services.monitoring.agentBlockers.enable = true;
  services.monitoring.doraMetrics.enable = true;
  services.zoteroTwitterFulltext.enable = true;

  # log-only (the default) - decisions get logged and reviewable on the
  # Self-Healing Grafana dashboard, nothing executes yet. propose-fix-pr
  # stays inert too (fixAllowList/fixRepoUrl/fixRepo left at their empty
  # defaults) - deliberately not turned on here; granting an LLM the
  # ability to open PRs against this repo is a separate decision for a
  # human to make explicitly, not a side effect of enabling detection.
  services.selfHealing.enable = true;

  # Daily Kanban (dotfiles) Todo -> AgentDrafts/ + plan-only worktrees
  # (see modules/obsidian/todo-agent/design.md).
  services.obsidianTodoAgent = {
    enable = true;
    repoDir = "/Users/ccycle/repositories/github.com/ccycle/dotfiles";
    model = "sonnet";
  };

  services.herdrGeminiMcp = {
    enable = true;
    port = 8765;
    publicBaseUrl = "https://mac-mini-m4-pro.tail769068.ts.net:8443";
    enableShellTool = true;
    allowedWorkspaces = {
      dotfiles = {
        path = "/Users/ccycle/repositories/github.com/ccycle/dotfiles";
        verifyProfile = "nix";
      };
    };
  };

  services.scheduledJobs.web.enable = true;

  services.resticBackup.sender = {
    enable = true;
    receiverHost = "mac-mini-m4";
  };

  # Enable macOS Remote Login (SSH on port 22)
  system.activationScripts.postActivation.text = ''
    if ! systemsetup -getremotelogin | grep -q "On"; then
      systemsetup -setremotelogin on
    fi
  '';
}
