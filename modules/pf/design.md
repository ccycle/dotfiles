# pf Design

## Purpose

Keep the host reachable only from loopback, the tailnet, and a few deliberate exceptions while the macOS Application Firewall (ALF) stays off.
Many macOS services (SSH, Screen Sharing, SMB, AirPlay, AltServer, rapportd) listen on every interface, so with ALF off they are reachable from any device on the LAN.

## Non-Goals

- Outbound filtering. Outbound traffic is always passed (and creates the state that lets replies back in).
- Managing ALF itself or the macOS sharing services (which shares exist, guest access). Those stay manual System Settings choices.
- Replacing Apple's `/etc/pf.conf`. The rules attach as a child of the `com.apple` anchor, which Apple's `anchor "com.apple/*"` already evaluates.

## Why pf Instead of ALF

On macOS 27, ALF runs as a NetworkExtension content filter that holds every new flow until `socketfilterfw` returns a verdict.
After a reboot into 27.3, `socketfilterfw` pinned a core identifying unsigned Nix-store binaries (code-signature lookups walking bundle directories), new flows to the host's own tailnet IP timed out, and Forgejo became unreachable.
Killing the daemon helped for about a minute; only turning ALF off recovered the host.
The same stall is reported on public macOS 27.2 ([Saffsanity/sill#314](https://github.com/Saffsanity/sill/issues/314)), and the 27.3 security notes ([HT 150143](https://support.apple.com/en-us/150143)) list no firewall fix.

ALF also cannot express the policy wanted here: it allows or blocks per application, not per port, source, or interface, so allowing sshd opens it to the LAN and the tailnet alike.
pf matches on packets and never identifies binaries, so it has no per-flow code-signature lookup to stall on.

## Rule Design

- Tailnet traffic is matched by Tailscale's address ranges, not by interface, because the tailscaled `utun` number changes across reboots and xnu's pf has no interface groups to match `utun*`.
- Matching by source address alone would let a LAN device spoof a tailnet source. `urpf-failed` drops any packet whose source does not route back out of the interface it arrived on; link-local traffic that needs no such check (DHCP replies, mDNS, IPv6 neighbor discovery) is passed before it.
- Every pass rule uses `flags any` so that connections already open when the rules load (such as the SSH session that triggered the deploy) keep working instead of being dropped mid-stream.
- The launchd job loads the rules once at boot and again whenever the rendered anchor changes; it is not a poller.

## Constraints

- The rules only take effect under the `anchor "com.apple/*"` that Apple's `com.apple.pfctl` boot job loads from `/etc/pf.conf`, so the loader waits for that job before loading. Reloading `/etc/pf.conf` later keeps the child anchor (verified in a VM).
- The failure mode is open, not closed: anything that flushes the anchor or disables pf (`pfctl -d`) stops inbound filtering silently until the next boot or deploy. Check with `sudo pfctl -a com.apple/900.dotfiles-tailnet-only-inbound -s rules`.

## Inventory (2026-12-23, mac-mini-m4-pro)

Measured with `lsof -nP -iTCP -sTCP:LISTEN -iUDP` (user processes only; `sudo -n` needs a password in agent shells), `launchctl print-disabled system`, `sharing -l`, `tailscale funnel status`, and the service modules in this repository.

Already tailnet- or loopback-bound, unaffected by pf:

- Caddy binds the tailnet IP and 127.0.0.1; dnsmasq binds only the tailnet IP; mosh-server binds the tailnet IP.
- The herdr-gemini-mcp Funnel on port 8443 proxies to 127.0.0.1:8765. Funnel traffic reaches tailscaled inside its own WireGuard/DERP connections, which arrive on the Tailscale UDP port or as replies to outbound connections, and tailscaled delivers it over lo0. No separate rule is needed.
- Time Machine (`/Volumes/TB4-TimeMachine`) is a local destination, not a network share.

Kept reachable from outside the tailnet:

- Tailscale's UDP port, so LAN and internet peers can open direct connections instead of falling back to DERP relays.
- DHCP replies, mDNS/Bonjour, and IPv6 neighbor discovery and ICMPv6 errors, which the LAN needs for addressing and discovery.
- SSH on port 22 from the LAN subnet: the host is headless, so this is the only remote way in when Tailscale is down. Port 2222 stays tailnet-only.
- The VM and container bridge subnets (apple/container's vmnet and OrbStack), whose guests are local to the host.

Blocked from the LAN by decision (reachable over the tailnet):

- SMB and Screen Sharing: every client is a tailnet member and connects by the tailnet name. A Finder sidebar entry found by Bonjour resolves to the LAN address and stops working.
- AltServer: it listens on a port that changes on every restart, so passing it would mean opening nearly every high LAN port. Wi-Fi refresh therefore fails; refreshing over a USB cable still works ([AltStore FAQ: AltServer](https://faq.altstore.io/altstore-classic/altserver)). This trades away the same-Wi-Fi refresh described in the [AltServer design](../altserver/design.md).
- AirPlay receiver and rapportd (Handoff/Continuity).

## Rollback

- Drop the rules immediately: `sudo pfctl -a com.apple/900.dotfiles-tailnet-only-inbound -F all`.
- Disable the feature permanently: turn the host's enable option off and deploy, then flush the anchor as above (the launchd job only loads rules; removing it does not unload them).
- Return to ALF: `sudo /usr/libexec/ApplicationFirewall/socketfilterfw --setglobalstate on`, accepting the macOS 27 stall described above.
