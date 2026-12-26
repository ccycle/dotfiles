# Git Module Design

## Purpose

Provide a consistent Git configuration across all machines, with credential management that works in both GUI and headless (SSH) sessions.

## Credential Management Strategy

HTTPS authentication uses `git-credential-oauth` (`credential.helper = [ "osxkeychain" "oauth -device" ]`), an OAuth credential helper that stores tokens (including refresh tokens, on Git ≥ 2.45) in the macOS keychain and falls back to device flow only when no valid token is cached.
Device flow displays a URL and a one-time code in the terminal; the user completes authentication on any device with a browser.
The `-device` flag avoids the browser-launch requirement that breaks in headless SSH sessions.

### Exception: Forgejo and GitHub use agent tokens

The macOS login keychain cannot be written from SSH sessions, so the keychain-backed path re-prompted for credentials on every push.
For these two hosts git reads the static, scoped [agent credentials](../agents/credentials/design.md), for every local user of git, human or agent.

Dangerous irreversible operations (history rewrite, branch deletion on the default branch) are blocked by GitHub rulesets.

## Non-Goals

- SSH transport for Git remotes.
  HTTPS is the standard; SSH URLs add a transport-level auth path to maintain.
- GUI-based OAuth flow.
  Disabled globally because the primary development environment is SSH into macOS.

## Rejected Alternatives

- **`osxkeychain` credential helper with manual PAT**: simpler, but requires the user to generate, rotate, and store PATs manually.
  The `oauth` helper automates the full token lifecycle for the human path; `osxkeychain` is kept only as the storage layer underneath it, not as a manual-PAT target.
- **SSH URLs for Git remotes**: would bypass credential helpers entirely, but introduces a parallel authentication mechanism at the transport level.
- **Git Credential Manager (GCM)**: used previously for the human path.
  Replaced because the git credential protocol has no attribute for GCM to persist an OAuth refresh token, so it fell back to a full device-flow prompt more often than the design intended (compounded by known upstream macOS keychain reuse bugs, e.g. git-ecosystem/git-credential-manager#1157 and #2079).
  `git-credential-oauth` supports storing refresh tokens under Git ≥ 2.45, so the device-flow prompt now recurs only when the refresh token itself expires, not on every push.
