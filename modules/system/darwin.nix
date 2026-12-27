{
  config,
  pkgs,
  inputs,
  system,
  username,
  ...
}:

{
  imports = [ ./launchd-removal/darwin.nix ];

  nixpkgs.hostPlatform = system;

  # Basic nix-darwin configuration
  nix.settings.experimental-features = [
    "nix-command"
    "flakes"
  ];
  nix.nixPath = pkgs.lib.mkForce [ "nixpkgs=${inputs.nixpkgs}" ];

  system.stateVersion = 5;

  system.defaults.NSGlobalDomain.KeyRepeat = 2; # key repeat rate: fast
  system.defaults.NSGlobalDomain.InitialKeyRepeat = 15; # delay until repeat: short
  system.defaults.NSGlobalDomain.AppleInterfaceStyle = "Dark"; # dark mode

  system.defaults.dock.mineffect = "scale";

  system.defaults.trackpad.Clicking = true; # tap to click
  system.defaults.trackpad.TrackpadThreeFingerDrag = true;

  security.pam.services.sudo_local = {
    enable = true;
    touchIdAuth = true; # use Touch ID for sudo authentication
    reattach = false; # disabled: causes sudo to freeze in SSH+tmux sessions (Touch ID prompt appears on physical Mac)
  };

  security.sudo.extraConfig = ''
    Defaults env_keep+=DOTFILES_DIR
    ${username} ALL=(ALL) NOPASSWD: /run/current-system/sw/bin/nix *
    ${username} ALL=(ALL) NOPASSWD: /nix/var/nix/profiles/default/bin/nix *
    ${username} ALL=(ALL) NOPASSWD: /bin/launchctl *
    ${username} ALL=(ALL) NOPASSWD: /run/current-system/sw/bin/darwin-rebuild *
  '';

  # Require full disk access
  system.defaults.universalaccess.reduceTransparency = true;
  system.defaults.universalaccess.reduceMotion = true;

  # Disable auto-correct
  system.defaults.NSGlobalDomain = {
    NSAutomaticCapitalizationEnabled = false;
    NSAutomaticSpellingCorrectionEnabled = false;
    NSAutomaticPeriodSubstitutionEnabled = false;
    NSAutomaticDashSubstitutionEnabled = false;
    NSAutomaticQuoteSubstitutionEnabled = false;
  };

  # Disable "play sound on startup"
  system.startup.chime = false;

  # https://discourse.nixos.org/t/ssl-ca-cert-error-on-macos/31171/11
  # nix-darwin runs only its fixed activation script names, so this must be preActivation:
  # https://github.com/nix-darwin/nix-darwin/blob/master/modules/system/activation-scripts.nix
  system.activationScripts.preActivation.text = ''
    echo "Regenerating /etc/nix/ca_cert.pem from macOS keychain..."
    {
      security export -t certs -f pemseq \
        -k /System/Library/Keychains/SystemRootCertificates.keychain
      security export -t certs -f pemseq \
        -k /Library/Keychains/System.keychain 2>/dev/null || true
    } > /etc/nix/ca_cert.pem.tmp
    mv /etc/nix/ca_cert.pem.tmp /etc/nix/ca_cert.pem
  '';

  security.pki.certificateFiles = map (f: ../monitoring/ca + "/${f}") (
    builtins.attrNames (builtins.readDir ../monitoring/ca)
  );

  # This is the main part
  nix.settings = {
    ssl-cert-file = "/etc/nix/ca_cert.pem";
  };
}
