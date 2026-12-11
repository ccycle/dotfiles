# herdr-gemini-mcp Design

## Purpose

Continue work from Web Gemini (Tasks / Chat) when local coding agents hit rate limits inside Herdr.
A single-binary Rust MCP server bridges cloud Gemini requests over Tailscale Funnel to local `herdr`, `git`, `rg`, and allowlisted verification commands on `mac-mini-m4-pro`.

## Why Funnel Is Permitted Here

Tailnet-only exposure remains the default for every other service.
Because Web Gemini runs in Google's cloud outside the tailnet, it cannot reach `.internal` vhosts.
To isolate this exception:

- [policy.hujson](../../tailscale/policy.hujson) grants `funnel` only to nodes tagged `tag:funnel-mcp`, rather than all `tag:server` hosts.
- Only `127.0.0.1:8765` is proxied, on public port 8443 (`tailscale funnel --bg --https=8443 8765`).
  Port 443 is ruled out: a Funnel/Serve handler on 443 makes tailscaled terminate TLS for all tailnet traffic to the node on 443, so Caddy never sees the handshake and every `.internal` site fails with `ERR_SSL_PROTOCOL_ERROR`.
- `/mcp` sits behind Axum Bearer token validation so unauthenticated traffic never reaches `rmcp`'s `StreamableHttpService`.
- `StreamableHttpServerConfig::allowed_hosts` restricts inbound `Host` headers to loopback hosts and the configured `publicBaseUrl` authority to block DNS-rebinding attacks.

## No SSE Priming Events

rmcp prepends an SSE priming event (empty `data:`, `id`, `retry`) to every response stream by default.
A packet capture of Web Gemini's connector on 2026-12-12 showed it completing OAuth, sending `initialize` twice, and sending nothing after either response began with that event, so the connector reported "We had trouble connecting to this server".
Both `StreamableHttpServerConfig::sse_retry` and `LocalSessionManager`'s `session_config.sse_retry` are therefore `None`.
The cost is that a client cannot resume a dropped stream with `Last-Event-ID`; every tool call here returns one response, so a dropped call is retried rather than resumed.

## OAuth 2.1 (PKCE + DCR) and Persistence

Web Gemini connects as a public OAuth 2.1 client using Dynamic Client Registration (`/oauth/register`) and PKCE (`S256`).

- Registration accepts only Google's OAuth redirect origins (`https://oauth-redirect.googleusercontent.com/`, `https://oauth-redirect-sandbox.googleusercontent.com/`, and `https://oauth-redirect-test.googleusercontent.com/`).
- `/oauth/authorize` requires `MCP_ADMIN_SECRET_FILE` (provisioned via [secrets-mac-mini-m4-pro.yaml](secrets-mac-mini-m4-pro.yaml) with sops-nix), checked with constant-time comparison and a 5-failures-per-minute rate limit.
- Registered clients, access tokens, and rotating refresh tokens persist to a `0600` JSON state file (`~/.local/state/herdr-gemini-mcp/oauth-state.json`) rather than SQLite to keep the binary small and dependency-light without C library linkage.

## High-Granularity Tools and Workspace Isolation

Web Gemini prompts for manual confirmation on write-capable MCP calls, so tools bundle multi-step operations into single calls:

- `list_workspaces` and `get_workspace_handoff` aggregate `herdr workspace list`, `herdr agent list`, `herdr agent read`, `git status`, `git diff --stat`, and `.herdr/handoff.md`.
- `read_files` and `search_code` canonicalize every path and reject escapes outside the configured workspace root.
- `apply_patch_and_verify` rejects patches targeting `.git/`, checks with `git apply --check`, applies the unified diff, and runs only the `VerifyProfile` (`cargo`, `nix`, `npm`, `none`) configured for that workspace.
- `save_handoff` writes `.herdr/handoff.md` (gitignored at the repo root) for when the local agent resumes.

## Deployment Checklist

1. Rotate `herdr_gemini_mcp_admin_secret` in [secrets-mac-mini-m4-pro.yaml](secrets-mac-mini-m4-pro.yaml) via `secret-rotate.sh --key herdr_gemini_mcp_admin_secret --from-prompt` so you have a memorable passphrase for the `/oauth/authorize` form.
2. Apply [policy.hujson](../../tailscale/policy.hujson) using the `tailscale-acl-apply` skill and assign `tag:funnel-mcp` to `mac-mini-m4-pro` in the Tailscale admin console.
3. Run `darwin-rebuild` on `mac-mini-m4-pro` and enable Funnel with `tailscale funnel --bg --https=8443 8765`, then register the connector URL with `:8443` in Web Gemini.
