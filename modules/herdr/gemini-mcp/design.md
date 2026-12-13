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

## Gemini-Compatible Tool Schemas

Web Gemini converts each MCP `inputSchema` into a Gemini function declaration, which accepts only an OpenAPI-style subset of JSON Schema.
`schemars` emits constructs outside that subset: `"type": ["string", "null"]` for `Option<T>`, `$defs` / `$ref` for enums such as `VerifyCmd`, `anyOf` with a null branch for optional enums, `format: "uint32"` for `u32`, and `additionalProperties: false` for `deny_unknown_fields`.
Gemini's connector reports any rejected declaration as the generic "We had trouble connecting to this server" after `initialize` succeeded, so the failure is invisible on the server.

`HerdrTools` therefore overrides `list_tools` and `get_tool` and rewrites every schema before it leaves the server: refs are inlined, null branches and `$schema` / `$defs` are dropped, and unsupported `format` values and boolean `additionalProperties` are removed.
Optional fields stay out of `required`, so they remain optional.
Request deserialization is unchanged and still rejects unknown fields; only the advertised schema loses that hint.
The rewrite panics on a recursive `$ref` instead of emitting a schema Gemini would reject, and a test fails on any `$ref`, `anyOf`, or non-string `type` in the `tools/list` HTTP response.

## HTTP Access Log

Every HTTP request logs method, path, the presence (never the value) of `Authorization` and `Mcp-Session-Id`, `Accept`, and the response status.
The log has no query string, request header values, or body, because `/oauth/authorize` carries `code` and `state` in the query and `/oauth/token` carries secrets in a form body.
A test sends sentinel secrets through every credential-bearing channel and fails if any appears in the log.
The log exists because a rejected `tools/list` or an `406` on a missing `Accept` media type otherwise leaves no trace in the rmcp session lines.

## Streamable HTTP Settings

`StreamableHttpServerConfig` keeps `legacy_session_mode: true` and `json_response: false`.

- `json_response` takes effect only when `legacy_session_mode` is `false` (documented on `StreamableHttpServerConfig::json_response` in rmcp 3.13), so setting it alone would change nothing.
- `legacy_session_mode: false` serves every request statelessly: no `Mcp-Session-Id`, and `GET /mcp` and `DELETE /mcp` answer `405`.
  A `2025-11-25` client that opens a standalone SSE stream or deletes its session on close would see errors, and no Web Gemini behavior shows that stateless mode is needed.
  It is the fallback to try if the access log shows Gemini failing on the session or on SSE responses after the schema fix.
- POST requests answer `406` unless `Accept` lists both `application/json` and `text/event-stream`, as the MCP transport spec requires of clients.
  The access log records `Accept` so a client that omits one shows up as a `406` line.

## OAuth 2.1 (PKCE + DCR) and Persistence

Web Gemini connects as a public OAuth 2.1 client using Dynamic Client Registration (`/oauth/register`) and PKCE (`S256`).

- Registration accepts only Google's OAuth redirect origins (`https://oauth-redirect.googleusercontent.com/`, `https://oauth-redirect-sandbox.googleusercontent.com/`, and `https://oauth-redirect-test.googleusercontent.com/`).
- `/oauth/authorize` requires `MCP_ADMIN_SECRET_FILE` (provisioned via [secrets-mac-mini-m4-pro.yaml](secrets-mac-mini-m4-pro.yaml) with sops-nix), checked with constant-time comparison and a 5-failures-per-minute rate limit.
- Registered clients, access tokens, and refresh tokens persist to a `0600` JSON state file (`~/.local/state/herdr-gemini-mcp/oauth-state.json`) rather than SQLite to keep the binary small and dependency-light without C library linkage.
- `GET /healthz` answers without authentication so a Funnel or uptime probe can tell a dead server from a rejected token.

### Long-lived, non-rotating tokens

The owner is the only user, and every re-authorization means opening the consent page by hand.
Access tokens therefore live 30 days, and a refresh token stays valid and is returned unchanged until its own 30-day expiry (the pattern used by [gemini-desktop-commander-mcp](https://github.com/kuraneko1/gemini-desktop-commander-mcp)).
Rotation would let the server detect a replayed refresh token, but a connector that loses one rotation response is locked out until the owner re-authorizes.
The cost is that a leaked refresh token works until it expires, so revocation is manual (see the emergency procedure below).

### One-click re-approval

The first approval with the admin secret sets a `__Host-` owner cookie (`HttpOnly; Secure; SameSite=Lax`) whose value is an expiry and an HMAC-SHA256 of it keyed by the admin secret.
Later consent pages show only the Approve button while that cookie verifies.
The server stores no cookie state, so rotating the admin secret invalidates every owner cookie at once.
HMAC is built on the existing `sha2` dependency instead of adding the `hmac` crate, and a test checks it against RFC 4231 vectors.

The one-click form needs CSRF protection that the password field used to give.
Each consent page sets a random `__Host-` CSRF cookie (`SameSite=Strict`) and embeds the same value in the form; a submit is rejected unless the two match.
A token bound only to the OAuth parameters was rejected because an attacker can fetch the form for their own parameters and replay its token from the owner's browser.

### Emergency revocation

1. Stop the agent: `launchctl bootout gui/$(id -u)/org.nixos.herdr-gemini-mcp`.
2. Delete `~/.local/state/herdr-gemini-mcp/oauth-state.json`, which drops every client, access token, and refresh token.
3. To also invalidate owner cookies, rotate `herdr_gemini_mcp_admin_secret` and run `darwin-rebuild`; otherwise bootstrap the agent again with `launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/org.nixos.herdr-gemini-mcp.plist`.
4. Remove and re-add the connector in Web Gemini.

## High-Granularity Tools and Workspace Isolation

Web Gemini prompts for manual confirmation on write-capable MCP calls, so tools bundle multi-step operations into single calls:

- `list_workspaces` and `get_workspace_handoff` aggregate `herdr workspace list`, `herdr agent list`, `herdr agent read`, `git status`, `git diff --stat`, and `.herdr/handoff.md`.
- `read_files` and `search_code` canonicalize every path and reject escapes outside the configured workspace root.
- `apply_patch_and_verify` rejects patches targeting `.git/`, checks with `git apply --check`, applies the unified diff, and runs only the `VerifyProfile` (`cargo`, `nix`, `npm`, `none`) configured for that workspace.
- `save_handoff` writes `.herdr/handoff.md` (gitignored at the repo root) for when the local agent resumes.
- `dispatch_worktree` hands a prompt to [dispatch.sh](../../agents/skills/herdr-worktree/scripts/dispatch.sh), and `create_worktree` runs `herdr worktree create`, so Gemini can start parallel work without a local agent.
- `commit_and_create_forgejo_pr` commits a linked worktree, pushes it to `origin`, and opens a Forgejo PR following the [forgejo-create-pr skill](../../agents/skills/forgejo-create-pr/SKILL.md). It never merges, force-pushes, or skips hooks.

### Input boundaries

Every tool takes typed fields and runs fixed argument vectors without a shell, so no input becomes a flag or a command string.

- Branch names (`name`, `into`, `branch`, `worktree`) must match `dispatch.sh`'s own rule, which also excludes a leading `-`, `/`, and `..`.
- `base` is limited to characters and shapes that `git check-ref-format` accepts and that cannot read as an option.
- `kind` is an enum, and request structs reject unknown fields, so extra flags fail at deserialization.
- A `worktree` argument resolves only to a linked worktree listed by `git worktree list` for the registered workspace, never to the main checkout. The resolved path becomes the boundary for path checks, and `verify_profile` comes from the parent workspace.
- The PR tool reads host and repository from the `origin` URL, as [api-url.sh](../../agents/skills/forgejo-create-pr/scripts/api-url.sh) does, and accepts no host or URL from the caller.
- The prompt for `dispatch_worktree` goes through a `0600` temporary file that is deleted after `dispatch.sh` returns.

### rbw must already be unlocked

Commit signing ([git-ssh-sign-rbw](../../git/user/git-ssh-sign-rbw.sh)) and the `fj` token both read from rbw, and a locked rbw-agent asks for the master password through pinentry, which no one sees under launchd.
The PR tool checks `rbw unlocked` and runs [signing-ready.sh](../../agents/skills/forgejo-create-pr/scripts/signing-ready.sh) before touching the worktree, and returns an error telling the owner to run `rbw unlock` locally.
Every external command also has a timeout, so a prompt that slips through ends the call instead of hanging it.

## Local Tests

Run the crate's tests with [cargo-test.sh](cargo-test.sh) instead of plain `cargo test`.
Outside the Nix build, the linker has no `libiconv` on its search path, so the script resolves it from the flake's pinned nixpkgs at run time rather than a hard-coded store path.
It also runs `git` without the user's global or system config, as the Nix check phase does, because an agent sandbox may deny reading the included gitconfig files and the tests then panic.

## Deployment Checklist

1. Rotate `herdr_gemini_mcp_admin_secret` in [secrets-mac-mini-m4-pro.yaml](secrets-mac-mini-m4-pro.yaml) via `secret-rotate.sh --key herdr_gemini_mcp_admin_secret --from-prompt` so you have a memorable passphrase for the `/oauth/authorize` form.
2. Apply [policy.hujson](../../tailscale/policy.hujson) using the `tailscale-acl-apply` skill and assign `tag:funnel-mcp` to `mac-mini-m4-pro` in the Tailscale admin console.
3. Run `darwin-rebuild` on `mac-mini-m4-pro` and enable Funnel with `tailscale funnel --bg --https=8443 8765`, then register the connector URL with `:8443` in Web Gemini.
