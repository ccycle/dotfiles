# macOS Settings Design

## Purpose

Every macOS setting that differs from the macOS default is declared in nix-darwin, so a host's look and behavior can be rebuilt from the repository.
Values shared by all hosts live in [darwin.nix](darwin.nix); values that only one host has are set in that host's module, such as [the mac-mini-m4-pro module](../mac-mini-m4-pro/darwin.nix).
A setting found on only one host stays there until it is also found on another; only mac-mini-m4-pro has been inventoried so far.

## Non-Goals

- Third-party app preferences. They belong to the app, change with its releases, and are not macOS settings; the inventory marks non-Apple domains `out-of-scope`.
- Reverting GUI changes on its own. nix-darwin only runs `defaults write` at activation, so a GUI change lasts until the next switch, and removing an option leaves its last value behind. The drift check reports this; it does not repair it.

## Three tools, one script

[macos-defaults.py](macos-defaults.py) keeps the inventory, the change capture, and the drift check in one place, because all three need the same two things: the live value of a key and the value nix-darwin declares for it.

The declared values come from the evaluated `system.activationScripts.userDefaults` and `defaults` text, not from the `system.defaults` option tree.
nix-darwin maps typed options onto domains in ways the option tree does not show (`trackpad` goes to two domains, `NSGlobalDomain` to `-g`, `controlcenter` to a ByHost path), and the activation text is the one place where the mapping is already applied.
`power.sleep` and `custom.power.startUpOnPowerConnect` do not use `defaults write`; they are read from their options and compared with `pmset -g custom`.

## Inventory and the exclusion list

macOS publishes no list of default values, and a plist holds app-internal state next to real settings, so "key present" does not mean "user changed it".
The inventory therefore prints every key that no declaration and no rule in [macos-defaults-exclude.tsv](macos-defaults-exclude.tsv) covers.
Each rule carries a reason, so the reviewer can see why a key is not declared:

| Reason         | Meaning                                                                                                                                                    |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `state`        | App or daemon bookkeeping (timestamps, counters, caches, window geometry, whole daemon domains).                                                           |
| `derived`      | A copy of a setting that macOS writes from another place (`com.apple.Accessibility` mirrors `universalaccess`; the PowerManagement plists mirror `pmset`). |
| `default`      | A key that holds the macOS default. The rule pins the value, so a later change brings the key back as a candidate.                                         |
| `setup`        | Chosen in Setup Assistant (language, region, Siri, input sources, Find My).                                                                                |
| `declined`     | Reviewed and deliberately left unmanaged (the Dock app list, alert volume, Liquid Glass tint).                                                             |
| `manual`       | Cannot be declared; see below.                                                                                                                             |
| `out-of-scope` | Non-Apple domains.                                                                                                                                         |

Daemon domains are excluded one by one, not through an allowlist of setting domains.
This keeps the list long, but a domain added by a future macOS release shows up as a candidate instead of being hidden.

Input sources are `setup`, not declared: HIToolbox changes take effect only after logout, and an input source whose IME is not installed breaks the menu.
The Dock list is `declined` because the server's Dock is rarely seen and every app change would need a Nix edit and a Dock restart.

## Drift check placement

The drift check runs at the end of [verify-change](../../.agents/skills/verify-change/scripts/check.sh) for the profile named after the current host, outside CI, and only reports.
Before a deploy, it shows which keys the next switch will change: newly declared values, and GUI changes that the switch would overwrite and that may be worth capturing first.
It does not fail the run, because every new declaration differs from the live value until it is deployed.

The comin health gate was rejected.
It runs right after activation has just written every declared key, so it would almost always find nothing, and a gate failure rolls back the generation, which is too strong for a preference mismatch.

## Updates and restarts on mac-mini-m4-pro

mac-mini-m4-pro downloads and installs macOS updates, security responses, and App Store updates by itself, restarting as needed.
After such a restart, the services that run as user agents come back only if the account logs in on its own, which depends on the manual auto-login step below.

## Manual steps

These settings cannot be declared and must be done by hand on a new host:

- Auto-login (`/Library/Preferences/com.apple.loginwindow autoLoginUser`): System Settings > Users & Groups > Automatically log in as. It needs `/etc/kcpassword`, which holds the obscured login password, and it does not work while FileVault is on.
- FileVault, Apple ID and iCloud, Find My, and Touch ID fingerprints.
- Privacy permissions (TCC: Full Disk Access, Accessibility, Screen Recording). `universalaccess` writes need Full Disk Access for the process running `darwin-rebuild`.
- The Time Machine destination (`tmutil setdestination`), because it needs the destination's credentials.
- GUI login items. Declare them as launchd agents instead.
- Settings stored in `-currentHost` domains. nix-darwin writes only the fixed paths its typed options use, so `CustomUserPreferences` cannot reach a ByHost UUID file.

## Adding a setting

Run `macos-defaults.py capture`, change the setting in System Settings, and press Enter.
It prints the changed keys as `CustomUserPreferences` or `CustomSystemPreferences`; use the typed `system.defaults.*` option instead when nix-darwin has one.
Keys matched by `state` or `derived` rules are left out of the output.
