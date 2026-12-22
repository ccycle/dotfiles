{ config, lib, ... }:

let
  cfg = config.custom.pf;
  anchorName = "com.apple/900.dotfiles-tailnet-only-inbound";
  anchorEtcPath = "pf.anchors/dotfiles-tailnet-only-inbound";
  appleRulesetWaitSeconds = 120;
  tailnetSources = "{ 100.64.0.0/10, fd7a:115c:a1e0::/48 }";

  passFromVmSubnet = subnet: "pass in quick from ${subnet} to any flags any keep state";
  passLanTcp =
    rule:
    "pass in quick proto tcp from ${rule.source} to any port ${toString rule.port} flags any keep state";
in
{
  imports = [
    ./options.nix
  ];

  config = lib.mkIf cfg.enable {
    environment.etc.${anchorEtcPath}.text = ''
      pass out quick all flags any keep state
      pass in quick on lo0 all flags any keep state
      pass in quick inet proto udp from any port 67 to any port 68 keep state
      pass in quick inet proto udp from any to 224.0.0.251 port 5353 keep state
      pass in quick inet6 proto udp from any to ff02::fb port 5353 keep state
      pass in quick inet6 proto icmp6 all icmp6-type { routersol, routeradv, neighbrsol, neighbradv, redir, toobig, unreach, timex, paramprob } keep state
      block drop in quick from urpf-failed to any
      pass in quick from ${tailnetSources} to any flags any keep state
      ${lib.concatMapStringsSep "\n" passFromVmSubnet cfg.hostVmSubnets}
      ${lib.concatMapStringsSep "\n" passLanTcp cfg.lanTcpAllow}
      pass in quick proto udp from any to any port ${toString cfg.tailscaleUdpPort} keep state
      block drop in quick all
    '';

    launchd.daemons.pf-tailnet-only-inbound = {
      serviceConfig = {
        RunAtLoad = true;
        StandardOutPath = "/var/log/pf-tailnet-only-inbound.log";
        StandardErrorPath = "/var/log/pf-tailnet-only-inbound.log";
      };
      script = ''
        set -eu
        appleRulesetLoaded() {
          job=$(/bin/launchctl print system/com.apple.pfctl) || return 1
          printf '%s\n' "$job" | /usr/bin/grep -qE '^	runs = [1-9]' &&
            printf '%s\n' "$job" | /usr/bin/grep -qE '^	state = not running'
        }
        waited=0
        until appleRulesetLoaded; do
          if [ "$waited" -ge ${toString appleRulesetWaitSeconds} ]; then
            echo "com.apple.pfctl has not loaded /etc/pf.conf after ${toString appleRulesetWaitSeconds}s; its anchor \"com.apple/*\" would not evaluate ${anchorName}" >&2
            exit 1
          fi
          sleep 1
          waited=$((waited + 1))
        done
        /sbin/pfctl -E
        /sbin/pfctl -a ${anchorName} -f ${config.environment.etc.${anchorEtcPath}.source}
        /sbin/pfctl -a ${anchorName} -s rules
      '';
    };
  };
}
