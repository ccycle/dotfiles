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

Every HTTP request logs method, path, the presence (never the value) of `Authorization`, the first 8 characters of `Mcp-Session-Id` (from the request, or from the response for the `initialize` that issues it), `Accept`, and the response status.
The prefix lets a `404` be matched to the `initialize` that issued its session, which shows whether the client replayed an ID from before a restart.
rmcp session IDs are UUIDv4, so 8 hex characters leave 90 random bits unknown, and `/mcp` still requires the Bearer token.
The log has no query string, other header values, or body, because `/oauth/authorize` carries `code` and `state` in the query and `/oauth/token` carries secrets in a form body.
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

## Sessions Survive Restarts

Every deploy restarts the launchd agent, and `LocalSessionManager` keeps sessions only in memory.
After the 2026-12-13 restart, Web Gemini kept sending its old `Mcp-Session-Id` even after a fresh OAuth flow, got `404` from rmcp, and never sent a new `initialize`, so the connector fell back to "not connected" with no error shown.
`StreamableHttpServerConfig::session_store` therefore points at a `0600` JSON file next to the OAuth state, holding each session's `initialize` parameters; on an unknown session ID rmcp replays `initialize` from it instead of answering `404`.

- A JSON file instead of SQLite, for the same reason as the OAuth state.
- Entries idle for 30 days (the access-token lifetime) are pruned, and the store keeps at most 256 sessions, dropping the least recently used, so a client that never sends `DELETE` cannot grow the file forever.
- An unparseable file is discarded with a warning instead of stopping the server: the worst case is the old behavior (clients see `404`), while a crash loop would take the OAuth endpoints down too.
- The `initialize` replay restores the handshake only; a tool call in flight during the restart is lost, and the client retries it.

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
2. Delete `~/.local/state/herdr-gemini-mcp/oauth-state.json` and `mcp-sessions.json`, which drops every client, access token, refresh token, and MCP session.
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
- `merge_forgejo_pr` merges an open, non-draft Forgejo PR for any allowed workspace via the Forgejo REST API (`POST /api/v1/repos/<owner>/<repo>/pulls/<n>/merge`) with `Do = "fast-forward-only"` and `head_commit_id` pinned to the verified head SHA (`fj pr merge` does not expose `fast-forward-only`). It authenticates with `MCP_FORGEJO_TOKEN_FILE` passed to `curl` over `-K -` stdin (never argv), verifies the PR reports `merged: true` afterwards, and refreshes `herdr-attachments` best-effort.
- `rebase_and_push_worktree` fetches `origin/<base>`, optionally commits pending changes when `commit_message` is provided, rebases a linked worktree onto `origin/<base>` (automatically running `git rebase --abort` on conflict), and updates the remote branch with `git push --force-with-lease`. It rejects the main checkout and protected branches (`main`, `master`) and checks `signing-ready.sh` before touching the worktree.
- `clone_repository` clones `https://<host>/<owner>/<repo>.git` into a clone root (see below), so Gemini can start on a repository that is not checked out yet. The argv is fixed (`git clone -- <url> <root>/<repo>`, no `--recursive`), host and owner come from the root rather than the caller, and an existing target is refused.
  It runs outside Seatbelt, like the `fj` tools, so the host-scoped git credential helper works; limiting it to the root's own host and owner keeps those credentials pointed at the owner's forge and keeps the server from fetching arbitrary URLs into the home directory.
- `run_readonly_fj` and `run_fj` run allow-listed `fj` subcommands directly (outside the shell Seatbelt sandbox, with `-H <host>` derived from `origin` and `--style minimal`) so Forgejo operations can use the sops-nix agent token without exposing `/run/secrets.d` to arbitrary shell scripts. `run_readonly_fj` (`readOnlyHint: true`) allows read-only queries (`pr view/search/status`, `pr review ... list`, `issue view/search/templates`, `repo view/readme/star-status/watch-status`, `release/tag list/view`, `actions tasks`, `whoami`, `version`). `run_fj` (`destructiveHint: true`) allows PR/issue updates and repository creation (`pr edit/comment/assign/unassign/close`, `issue create/edit/comment/assign/unassign/close`, `repo create`) while keeping `pr merge`, `repo delete`, `auth`, and `actions secrets/variables` out of the allow-list. Both reject `-H`/`--host`, `-C`/`--cwd`, `-R`/`--remote`, and `-r`/`--repo` before `--`, and `repo create` additionally rejects `-p`/`--push` and `-S`/`--ssh` so it cannot push the workspace's branch or mutate local remotes.

### Workspaces file

The registered workspaces live in a TOML file outside git (`services.herdrGeminiMcp.workspacesFile`), so the owner adds a repository by editing it, with no PR, deploy, or restart.

- The file is read on every workspace lookup, with no cache: an edit applies on the next call, and there is no invalidation to get wrong. The file is a few lines, so the cost is a read and a `canonicalize` per call.
- Any problem fails the call with a message naming the file, and the server refuses to start while the file is invalid. A half-valid file never yields a partial workspace list.
- Each root must be an absolute path to a git checkout, may not be `$HOME` or `/`, and may not contain or sit inside the file's own directory or any path the shell tools deny.
  `apply_patch_and_verify` and the git tools write under the root outside Seatbelt, so a root containing the config directory would let a patch rewrite the allowlist itself.
- These rules are hardcoded rather than listed in the file, because whoever can edit the file could edit such a list too. For the same reason the file is rejected when group- or world-writable.
- The shell tools deny reads and writes of the file's directory, so neither a script nor a patch can change which workspaces exist.

#### Clone roots

A `[[root]]` entry names a ghq-style `<ghq root>/<host>/<owner>` directory, so every repository of that Forgejo owner is usable without a file edit per repository.

- On each lookup, every direct child that is a git checkout whose `origin` is `https://<host>/<owner>/...` (the root's last two path components) becomes a workspace named after the directory. Children that fail a check (not a checkout, another origin, a symlink leading out of the root, a protected path) are skipped; the root itself passes the same fail-closed checks as a workspace path except the `.git` requirement, and a bad root fails the load.
- Discovered workspaces always get `verify = "none"`. `apply_patch_and_verify` runs the verify profile outside Seatbelt right after applying the caller's patch, so a profile on a repository nobody reviewed into the file would run caller-written code (`build.rs`, npm scripts, `check.sh`) unsandboxed. Their tests go through `run_shell` instead.
- An explicit `[[workspace]]` wins over a discovered one with the same name, which is how the owner grants a verify profile to a discovered repository.

### Input boundaries

Every tool except the two shell tools takes typed fields and runs fixed argument vectors without a shell, so no input becomes a flag or a command string.

- Branch names (`name`, `into`, `branch`, `worktree`) must match `dispatch.sh`'s own rule, which also excludes a leading `-`, `/`, and `..`.
- `base` is limited to characters and shapes that `git check-ref-format` accepts and that cannot read as an option.
- `kind` is an enum, and request structs reject unknown fields, so extra flags fail at deserialization.
- A `worktree` argument resolves only to a linked worktree listed by `git worktree list` for the registered workspace, never to the main checkout. The resolved path becomes the boundary for path checks, and `verify_profile` comes from the parent workspace.
- The PR tool reads host and repository from the `origin` URL, as [api-url.sh](../../agents/skills/forgejo-create-pr/scripts/api-url.sh) does, and accepts no host or URL from the caller.
- The prompt for `dispatch_worktree` goes through a `0600` temporary file that is deleted after `dispatch.sh` returns.

### Shell tools behind Seatbelt

Investigation, benchmarks, and verification scripts need arbitrary commands, which the typed tools above cannot cover without one tool per command.
`run_readonly_shell` and `run_shell` accept a zsh script and run it as `sandbox-exec -p <profile> /bin/zsh -lc <script>` in the resolved workspace or worktree.

- Two tools instead of one with a mode flag, so the MCP annotations differ: `run_readonly_shell` is `readOnlyHint: true`, so a client that confirms write-capable calls can treat it differently from `run_shell` (`destructiveHint: true`).
  The hint is only honest because the sandbox enforces it.
- `run_readonly_shell` denies every file write except `/dev/null`, `/dev/tty`, and `/dev/dtracehelper`.
  `run_shell` allows writes except under `/Volumes`, so external and backup volumes stay out of reach.
- Both deny reads and writes of credential stores: `~/.ssh`, `~/.config/sops`, both rbw data directories, `~/.gnupg`, `~/.aws`, this server's state directory (OAuth state and MCP sessions), the workspaces file's directory, and `/run/secrets.d`, where sops-nix places the admin secret file readable by the owner.
  Seatbelt matches real paths, so each path is listed both as configured and canonicalized.
- The profile starts from `(allow default)` rather than deny-by-default: a deny-by-default profile has to enumerate every system path that zsh, git, cargo, and nix read, and breaks on each toolchain change.
  The consequence is that "read-only" means no file writes only. Network access, Unix-socket IPC (such as `herdr` or `launchctl` commands), and signals to the owner's processes stay allowed.
- Variables whose names start with `MCP_` are removed from the child environment, so the script cannot learn the admin secret's location or the state path from it.
- The child runs in its own process group, which is killed when the call ends or times out (default 60 s, max 300 s), so a benchmark's helper processes do not outlive the call. A process that calls `setsid` escapes this.
  stdout and stderr share one pipe so their order is kept, and only the first 128 KiB is returned while the rest is drained and counted.
- Every call logs tool, workspace, worktree, exit status, elapsed time, and the script's first line, so the owner can audit what Gemini ran.

Tests that run `sandbox-exec` are named `sandbox_*` and skipped by the Nix build's `checkPhase` ([drv.nix](drv.nix)): the darwin builder already runs inside a Seatbelt sandbox, and macOS refuses a nested `sandbox_apply` with `EPERM` (observed as exit 71 on 2026-12-14).
They run with a plain `cargo test` in this directory, and their assertions match the denied command's own error so that a refused `sandbox_apply` fails them instead of passing as a denial.

`services.herdrGeminiMcp.enableShellTool` defaults to `false`; when false, both tools stay advertised but refuse every call with an error naming the option, so a host without it fails loudly instead of the tools silently vanishing.

### Signing is checked before the worktree is touched

Commit signing and the `fj` token use [the agent credentials](../../agents/credentials/design.md), so no unlock is needed under launchd.
The PR tool runs [signing-ready.sh](../../agents/skills/forgejo-create-pr/scripts/signing-ready.sh) before touching the worktree.
Every external command also has a timeout, so a prompt that slips through ends the call instead of hanging it.

## Build Reproducibility

[drv.nix](drv.nix) is the repository's reference for native build dependencies.
`rustPlatform.buildRustPackage` supplies the Rust toolchain, `cargoLock.lockFile` pins the crate graph, and `libiconv` is a `buildInput` on Darwin.
The Nix build runs in the sandbox, so it never reads `LIBRARY_PATH` or `C_INCLUDE_PATH` from the user's shell.
A plain `cargo test` in this directory uses the local rustup toolchain and Apple clang, which finds the SDK's libiconv without those variables; the policy and its rationale live in [the build-tools design](../../build-tools/design.md).
New native projects follow the same shape: declare toolchains and C libraries in their own derivation or devShell instead of the home profile.

## Deployment Checklist

1. Rotate `herdr_gemini_mcp_admin_secret` in [secrets-mac-mini-m4-pro.yaml](secrets-mac-mini-m4-pro.yaml) via `secret-rotate.sh --key herdr_gemini_mcp_admin_secret --from-prompt` so you have a memorable passphrase for the `/oauth/authorize` form.
2. Apply [policy.hujson](../../tailscale/policy.hujson) using the `tailscale-acl-apply` skill and assign `tag:funnel-mcp` to `mac-mini-m4-pro` in the Tailscale admin console.
3. Run `darwin-rebuild` on `mac-mini-m4-pro` and enable Funnel with `tailscale funnel --bg --https=8443 8765`, then register the connector URL with `:8443` in Web Gemini.
