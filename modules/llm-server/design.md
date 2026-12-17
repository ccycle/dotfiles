# LLM Server Design

## Purpose

Declaratively manage local LLM hosting on mac-mini-m4-pro using Ollama
and its MLX runner, exposed to tailnet clients via Caddy.

## Why Ollama (MLX Runner)

On Apple Silicon, Ollama runs supported architectures on its own MLX
runner instead of llama.cpp. Measured on this host (M4 Pro, 64 GB) with
the same ~6.2k-token prompt, thinking off, a per-run nonce to defeat
prefix caching, and the median of 3 runs:

| Model              | llama-swap + llama.cpp (GGUF Q4) | Ollama MLX (NVFP4)      |
| ------------------ | -------------------------------- | ----------------------- |
| Qwen3.6-35B-A3B    | 9.86 s TTFT, 40.8 tok/s          | 6.86 s TTFT, 85.5 tok/s |
| Ornith-1.5-35B-A3B | 10.08 s TTFT, 48.7 tok/s         | 6.48 s TTFT, 78.1 tok/s |

The quantization formats differ (GGUF Q4_K vs NVFP4), so the gap mixes
engine and format, but it is the engine/format pair actually available
on each side. A 1.6–2.1× decode speedup outweighs everything llama-swap
offered on top.

## Model Choice for Coding Agents

Measured on 2026-12-14 with a two-turn agent workload (~9k-token system
prompt with code context and tool definitions, then a short follow-up on
the same prefix; thinking off; medians of the warm runs):

| Runtime / model                              | Prefill tok/s | Decode tok/s | Second client interleaved |
| -------------------------------------------- | ------------- | ------------ | ------------------------- |
| Ollama 0.40.16 `qwen3.6:35b-mlx`             | 905           | 85.8         | prefix still cached       |
| Ollama 0.40.22 `qwen4:35b-a3b-nvfp4`         | 770           | 62.6         | prefix still cached       |
| Ollama 0.40.22 `qwen4:35b-a3b-dflash2-nvfp4` | 805           | 54.8         | prefix still cached       |
| MTPLX 3.0.1 Qwen4-35B-A3B Optimized-Speed    | 746           | 74.5         | full re-prefill each turn |
| Strata 0.2.29 Qwen4-35B-A3B Balanced         | 146           | 57.6         | prefix still cached       |

`qwen3.6:35b-mlx` has the fastest decode (85.8 tok/s vs 62.6 for
`qwen4:35b-a3b-nvfp4`) and stays the latency-first choice.
`catalog.json`'s `codingAgentModel` is `qwen4:35b-a3b-nvfp4`: it is the
only Qwen4 build that both fits beside this host's other services
(about 47 GB used with it loaded) and keeps every client's prefix
cached. Its manifest requires Ollama 0.40.21 or later.
The DFlash2 variant is left out: its draft is accepted 60–100% of the
time, yet decode is slower than without it.

## December 2026 Lineup Validation

Measured on 2026-12-17 against the running Ollama 0.40.22
(`/api/show` for capabilities, `/api/ps` for resident size, and a
one-shot `/api/chat` probe with `think: false` and temperature 0: 3
tool-call trials, one Japanese reply, one single-function code edit):

| Model                 | Resident | Context | Capabilities                   | Probe                     |
| --------------------- | -------- | ------- | ------------------------------ | ------------------------- |
| `qwen4:35b-a3b-nvfp4` | 22 GB    | 262144  | vision, tools, thinking        | 3/3 tools, JA ok, edit ok |
| `qwen3.6:35b-mlx`     | 21.6 GB  | 131072  | vision, tools, thinking        | 3/3 tools, JA ok, edit ok |
| `ornith-1.5:35b-mlx`  | 19.2 GB  | 262144  | tools, thinking                | 3/3 tools, JA ok, edit ok |
| `qwen3.8:27b-nvfp4`   | 17.2 GB  | 262144  | vision, tools, thinking        | 3/3 tools, JA ok, edit ok |
| `gemma4:12b-nvfp4`    | 7 GB     | 262144  | vision, audio, tools, thinking | 3/3 tools, JA ok, edit ok |
| `gemma4:26b-mlx`      | 17.1 GB  | 131072  | vision, tools, thinking        | not probed                |

The probe is a smoke floor, not a ranking: the sampled tasks were too
easy to separate the models, so reliability did not justify changing the
speed-based choice. All five probed models pass tool calling, Japanese,
and a small edit with `think: false`.

Roles in [catalog.json](catalog.json):

- `qwen4:35b-a3b-nvfp4` — primary coding/agentic MoE and
  `codingAgentModel` (consumed by [route.sh](../agents/skills/herdr-worktree/scripts/route.sh)
  and [claude-local](../claude/home.nix)).
- `qwen3.6:35b-mlx` — fastest 35B decode.
- `qwen3.8:27b-nvfp4` — dense knowledge/review model (18 GB download).
- `gemma4:12b-nvfp4` — lightweight multimodal/helper (7.7 GB download,
  adds audio input).
- `gemma4:26b-mlx` — larger Gemma 4 alternative already present.
- `qwen3-coder-next` — rejected from the catalog (below).

### Why `qwen3-coder-next` Is Not in the Catalog

Ollama's `qwen3-coder-next` tags are `q4_K_M` (52 GB) and `q8_0`
(85 GB) only; there is no MLX or NVFP4 tag, so it would run on the
llama.cpp runner and lose the MLX speedup. Memory measured on this host:
with no model loaded `top` reported 40–52 GB used (23–11 GB unused);
loading the 22 GB-resident `qwen4` brought that to 63 GB used with
112 MB unused and about 5 GB of swap in use. A 52 GB model cannot
co-reside with the 24/7 services in 64 GB, so it is left out of
`catalog.json` (the provisioning agent pulls every catalog entry, see
[options.nix](options.nix)). A manual on-demand pull with services
stopped is the only remaining option, and it still forgoes MLX.

The earlier objection to Ollama — that its model registry is an
imperative store — is handled by treating the registry as a cache that
`catalog.json` fills: the `llm-server-models` agent pulls (or imports)
every catalog model and is idempotent, so the declared catalog, not
manual `ollama pull`, decides what is present. Models removed from the
catalog are not deleted from the store (see Non-Goals).

## Why Upstream's Binary, Not nixpkgs's ollama

nixpkgs's ollama is built without the MLX runner, which is the whole
reason for choosing Ollama. The upstream darwin release tarball is
pinned by hash instead; see [drv.nix](drv.nix).

## catalog.json — Single Source of Truth

`catalog.json` is a non-Nix data file that defines the model catalog
(Ollama model names, context lengths, thinking defaults, and an optional
Hugging Face import source) and the provider metadata (ID, display
name, baseURL). It is consumed by:

- `options.nix` (darwin eval): generates the server environment, the
  model-provisioning agent, and the Caddy vhost.
- [modules/opencode/home.nix](../opencode/home.nix) and
  [modules/pi/home.nix](../pi/home.nix) (home eval): generate each
  client's provider and model entries from the same catalog.
- [modules/agents/skills/herdr-worktree/scripts/route.sh](../agents/skills/herdr-worktree/scripts/route.sh)
  (runtime): reads `codingAgentModel` and `provider.baseURL` for the
  local Ollama fallback.
- [modules/claude/home.nix](../claude/home.nix) (home eval): generates
  the `claude-local` wrapper from `codingAgentModel`, its context
  length, and `provider.baseURL`.

A shared `.nix` file would be flagged as `flat-submodule` by the
package-by-feature checker. A JSON data file read via
`builtins.fromJSON` passes the checker because it only scans `.nix`
path references.

## Hugging Face Imports

Some models (Ornith) exist on Ollama's registry only as GGUF, which
runs on the llama.cpp engine and loses the speedup. Their bf16 MLX
safetensors repo on Hugging Face is imported and quantized locally with
`ollama create -q nvfp4` instead. Import was validated by hand before
being declared: same architecture (`qwen3_5_moe`) as a registry MLX
model, ~80 s to quantize, correct code/Japanese/tool-call output.

## Why a User Agent, Not a System Daemon

Inference uses Metal. Metal access from root daemons is uncertain on
macOS. A user agent (`launchd.user.agents`) matches the cachix
watch-store precedent and guarantees Metal works.

## Why Weights and KV Cache Stay on the Internal Disk

`custom.storage.volumes.llm-server` (model weights) and `kvCacheDir` (the persistent KV cache) both point under `~/Library/Caches`, in separate directories, instead of the external volume the other services share:

1. **TCC.** llm-server is a user agent that reads its files on the host, not through Docker, and macOS denies such jobs access to external volumes (see [the storage design](../storage/design.md)). The host-volume assertion fails evaluation for a `/Volumes` path in either option.
2. **No speed to gain.** Measured with fio on 2026-12-17 (direct I/O, 16 GiB file, one run each), the internal SSD and the WD_BLACK SN850X over Thunderbolt 5 are in the same class: sequential read 4.5 vs 5.2 GB/s, sequential write 6.2 vs 4.5 GB/s, 4 KiB random read 110k vs 82k IOPS.
3. **Room.** The internal disk has about 500 GB free; the catalog uses 116 GB and the KV cache is capped at `kvCacheDiskSize`.

## Why a Persistent KV Cache

Ollama 0.40.22 accepts the undocumented `OLLAMA_KV_CACHE_DIR` and `OLLAMA_KV_CACHE_DISK_SIZE` (they appear in its logged server config).
With them set, prompt prefixes survive a model unload.
Measured on 2026-12-17 with `qwen3.6:35b-mlx` and a 7.9k-token prompt: cold prefill 9.29 s; the same prompt after unloading and reloading the model (4.6 s load) prefilled in 0.044 s from the disk cache, which used 702 MB.
One loaded model at a time and an idle `ttl` mean agent sessions regularly lose their in-memory prefix, so this turns most re-prefills into a disk read.
The cost is write volume on the soldered internal SSD; the size cap bounds space, not writes.

## Why Both HTTP and HTTPS (ca.caddy Pattern)

The vhost listens on both `http://` and `https://` with `import
internal_tls`. Caddy's auto-HTTPS generates a 308 redirect for any
hostname that appears in an HTTPS site block; an HTTP-only vhost would
be redirected to an HTTPS endpoint with no certificate, breaking the
connection. HTTP is used by clients that don't trust the internal CA
(notably opencode/Bun); HTTPS works for clients that do. Tailscale
WireGuard encryption makes HTTP safe on the tailnet.

## Non-Goals

- **No authentication.** Tailscale ACLs are the access boundary.
- **No LAN exposure.** Caddy binds to the Tailscale IP only.
- **No multi-model residency.** One loaded model at a time — the Mac
  mini has limited unified memory.
- **No Ollama cloud features.** Inference stays on this host.
- **No pruning of models dropped from the catalog.** Deleting tens of
  GB automatically on a catalog edit is too destructive; remove them
  with `ollama rm`.
- **No per-model server context length.** Ollama has one server-wide
  value, set to the largest catalog entry; smaller catalog values only
  cap what clients request.

## Constraints

- First chat request per model takes tens of seconds (model load).
- Port 11434 on 127.0.0.1 must not collide with another Ollama (e.g.
  Ollama.app).
- The KV cache knobs are undocumented upstream and may change with an
  Ollama bump; check the "server config" log line after upgrading.
- The first provisioning run downloads every catalog model; a Hugging
  Face import needs room for its full bf16 checkpoint (~70 GB) inside
  `modelsDir` until quantization finishes.

## Rejected Alternatives

- **llama-swap + llama.cpp + mlx-lm** (this module's previous design) —
  measured 1.6–2.1× slower decode than Ollama's MLX runner on the same
  models (see above), and required Metal-wheel overrides to get mlx at
  all.
- **LM Studio server** — GUI-managed state, no declarative context
  length. See [modules/lm-studio/design.md](../lm-studio/design.md).
- **Ollama.app** — same engine, but installed and updated outside Nix.
- **vLLM** — overkill for single-user serving; no macOS Metal support.
- **MTPLX** (formerly a sibling module) — its fastest Qwen4 decode does
  not pay for the rest: it keeps one session's KV cache, so two agent
  sessions taking turns re-prefill their whole context every turn, and
  the model stays resident with no idle unload. It also needed an
  imperative DMG install outside Nix.
- **Strata** — on the M4 Pro most expert matmuls run on the CPU, so
  prefill is about 6× slower than Ollama's (a 9k-token first turn waits
  about 60 s).
