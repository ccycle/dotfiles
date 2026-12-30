# LLM Server Design

## Purpose

Declaratively manage local LLM hosting on mac-mini-m4-pro using oMLX 0.8.9
(Apple Silicon MLX inference server with continuous batching and paged SSD KV
caching), exposed to tailnet clients via Caddy.

## Why oMLX 0.8.9

Measured on this host (Apple M4 Pro, 64 GB) in
[the December 2026 engine benchmark](../../docs/llm-engine-benchmark-2026-12.md),
oMLX was the fastest server for `Qwen4-35B-A3B` across single-client decode,
two-client concurrency, and 32K prefill:

| Metric                    | Ollama 0.40.22 (`qwen4:35b-a3b-nvfp4`) | oMLX (`Qwen4-35B-A3B-MLX-4bit`, SSD + 8GB hot cache) |
| ------------------------- | -------------------------------------- | ---------------------------------------------------- |
| Agent turn-1 decode       | 57.8 tok/s                             | 90.5 tok/s (+57%)                                    |
| 2-client aggregate decode | 58.5 tok/s                             | 89.0 tok/s (+52%)                                    |
| Cold 32K prefill          | 739 tok/s (44.4 s)                     | 778 tok/s (42.3 s)                                   |
| Interleaved turn-2 TTFT   | 0.24 s                                 | 0.57–0.60 s                                          |
| Peak footprint            | 36.0 GB                                | 42.0 GB                                              |

oMLX 0.8.9 (stable release) ships a signed, notarized macOS app bundle
(`oMLX-0.8.9-macos26-27.dmg`) that bundles its Python/MLX runtime and native
Metal custom kernels, supports both `Qwen4-35B-A3B` and `Mistral 5 Nano
Preview` (`NemoChonk-Nano-95B-A7B-Preview`) with Lightning MTP, and serves
both OpenAI (`/v1/chat/completions`, `/v1/models`) and Anthropic
(`/v1/messages`) APIs natively.

## Model Lineup (`catalog.json`)

Aligned with the LLMCheck Mac mini M4 Pro (64 GB) top picks while staying
within the 48 GiB GPU wired memory limit (`reservedMB = 16384` in
[the GPU wired limit design](../gpu-wired-limit/design.md)) so always-on
24/7 services stay out of swap:

- `Qwen4-35B-A3B-MLX-4bit` (`unsloth/Qwen4-35B-A3B-MLX-4bit`, ~33.0 GiB) —
  primary coding/agentic MoE and `codingAgentModel` (consumed by
  [route.sh](../agents/skills/herdr-worktree/scripts/route.sh),
  [claude-local](../claude/home.nix), [pi](../pi/home.nix),
  [opencode](../opencode/home.nix), [dsh](../dsh/home.nix), and
  [self-healing](self-healing/options.nix)).

## Why Upstream's App Bundle, Not a PyPI/uv Venv

The upstream `oMLX-0.8.9-macos26-27.dmg` contains `oMLX.app` with embedded
`venvstacks` Python layers and precompiled Metal custom kernels (which
otherwise require full Xcode). Pinning the DMG by SHA-256 in
[drv.nix](drv.nix) keeps the build pure and reproducible in Nix while
preserving the upstream signature (`dontFixup = true`).

## `catalog.json` — Single Source of Truth

[catalog.json](catalog.json) defines the provider metadata and model catalog
(model IDs, context lengths, thinking defaults, and Hugging Face sources). It
is consumed by:

- [options.nix](options.nix) (darwin eval): generates the oMLX launchd agent,
  the `llm-server-models` Hugging Face provisioning agent, and the Caddy vhost.
- [modules/opencode/home.nix](../opencode/home.nix),
  [modules/pi/home.nix](../pi/home.nix), and
  [modules/dsh/home.nix](../dsh/home.nix) (home eval): generate each client's
  provider and model entries.
- [modules/agents/skills/herdr-worktree/scripts/route.sh](../agents/skills/herdr-worktree/scripts/route.sh)
  (runtime): reads `codingAgentModel` and `provider.baseURL` and checks
  `/v1/models` for the local fallback.
- [modules/claude/home.nix](../claude/home.nix) (home eval): generates the
  `claude-local` wrapper from `codingAgentModel`, its context length, and
  `provider.baseURL`.

## Why a User Agent, Not a System Daemon

Inference uses Metal. Metal access from root daemons is uncertain on macOS.
A user agent (`launchd.user.agents`) guarantees Metal works.

## Why Weights, Runtime State, and KV Cache Stay on the Internal Disk

`custom.storage.volumes.llm-server` (`modelsDir`), `basePath`, and
`kvCacheDir` all point under `~/Library/Caches` instead of the external
volume:

1. **TCC.** `llm-server` is a user agent reading host files directly, and
   macOS denies such jobs access to `/Volumes/*` (see
   [the storage design](../storage/design.md)).
2. **Same I/O class.** Measured on 2026-12-17, the internal SSD and the
   external Thunderbolt 5 SSD are in the same performance class.
3. **Capacity.** The internal SSD has >450 GB free; `Qwen4-35B-A3B-MLX-4bit`
   uses ~34 GiB and the paged SSD KV cache is capped at `kvCacheDiskSize`
   (64 GB).

## Why Paged SSD + Hot RAM KV Cache, `--memory-guard-gb 44`, and Concurrency Cap

oMLX persists KV cache blocks in two tiers: a 4 GB in-memory hot cache
(`--hot-cache-max-size`) and a 64 GB paged SSD cold cache
(`--paged-ssd-cache-dir`, `--paged-ssd-cache-max-size`). Prefix caches
survive model evictions and restarts. Reducing the hot RAM cache from 8 GB to
4 GB frees 4 GB of headroom for concurrent KV caches and always-on services
while keeping the NVMe paged SSD cache at 64 GB.

On this 64 GB host, `--memory-guard safe` computed a 32.5 GB process ceiling
(measured in `/var/tmp/llm-server.log`), which is below
`Qwen4-35B-A3B-MLX-4bit` (~33.5 GiB weights), whereas `--memory-guard off`
with the default `max_concurrent_requests = 8` and `chunked_prefill = false`
allowed concurrent long-context prefills to exhaust host RAM and freeze the
machine. Instead, `mac-mini-m4-pro` uses `--memory-guard-gb 44` (4 GiB below
the 48 GiB `iogpu.wired_limit_mb` cap in
[modules/gpu-wired-limit](../gpu-wired-limit/design.md)),
`--max-concurrent-requests 2`, and `scheduler.chunked_prefill = true` /
`scheduler.concurrent_priority = "prefill"` synced into `settings.json` before
launch. Stress-tested on 2026-12-30 with four simultaneous 23K-token distinct
prompts (92.5K cold prompt tokens): peak wired memory stayed at 38.9 GiB,
swapouts remained 0, system-wide free memory stayed at 29–30%, and both
2-request batches completed at 84.6–94.6 tok/s aggregate without host stalls.

## Why Both HTTP and HTTPS (`ca.caddy` Pattern)

The vhost listens on both `http://` and `https://` with `import internal_tls`
so clients that do not trust the internal CA (such as opencode/Bun) work over
Tailscale WireGuard while browsers and curl can use HTTPS.

## Constraints

- Port 8000 on `127.0.0.1` must not collide with another service (enforced by
  `networking.loopbackPorts`).
- Model provisioning downloads catalog models from Hugging Face into
  `modelsDir`; each model directory gets a `.complete` marker once finished so
  launchd retries resume cleanly.
- To keep disk usage aligned with `catalog.json` without touching manually
  placed or in-progress directories, `llm-server-models` automatically prunes
  direct subdirectories of `modelsDir` that carry a `.complete` marker and are
  no longer listed in `catalog.json`.
- Because oMLX only scans `--model-dir` at startup, `llm-server-models`
  restarts `llm-server` via `launchctl kickstart` whenever models are
  downloaded or pruned, or when a catalog model is missing from `/v1/models`.

## Rejected Alternatives

- **`NemoChonk-Nano-95B-A7B-Preview-oQ3e-mtp` under the 48 GiB GPU limit** —
  measured 30.9 tok/s on short prompts, but actual resident memory reached
  47.09 GiB (leaving only 0.91 GiB under `iogpu.wired_limit_mb=49152`), causing
  Metal OOM (`kIOGPUCommandBufferCallbackErrorOutOfMemory`) on ~6.6K-token
  agent prompts.

- **Ollama 0.40.22/0.40.26 (MLX runner)** — measured 57.8 tok/s on Qwen4 vs
  oMLX's 90.5 tok/s, and its `mistral-5-nano:95b-a7b-nvfp4` build (53–54 GB)
  exceeds the 48 GiB GPU wired limit reserved for 24/7 services.
- **vllm-mlx** — measured 43 tok/s with no prefix cache reuse on Qwen4.
- **Strata** — MoE experts ran on CPU on M4 Pro, making 32K cold prefill 5.4×
  slower than oMLX.
- **llama-swap + llama.cpp** — slower decode than MLX on Apple Silicon.
