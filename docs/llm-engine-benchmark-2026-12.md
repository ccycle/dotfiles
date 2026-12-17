# Local LLM Engine Benchmark (2026-12-17)

Head-to-head comparison of local inference servers on mac-mini-m4-pro
(Apple M4 Pro, 64 GB, macOS 27.2.1), run with
[engine-bench.py](../.agents/skills/smoke-test-llm-server/scripts/engine-bench.py)
on top of the two-turn coding-agent workload of
[agent-bench.py](../.agents/skills/smoke-test-llm-server/scripts/agent-bench.py).
Raw results: [llm-engine-benchmark-2026-12.jsonl](llm-engine-benchmark-2026-12.jsonl).

## Result

oMLX is the fastest way to serve Qwen4 on this host. It beats Ollama's
`qwen4:35b-a3b-nvfp4` on every metric except warm second-turn TTFT:

- 90.5 vs 57.8 tok/s decode on the agent turn (+57%)
- 89.0 vs 58.5 tok/s aggregate decode with two concurrent clients (+52%)
- 778 vs 739 tok/s cold prefill at 32K tokens
- the prefix cache is kept for both clients when sessions interleave

Its Qwen4 decode matches the current default, Ollama `qwen3.6:35b-mlx`
(90.5 vs 88.6 tok/s), and its 32K cold prefill is 1.5× faster (42.3 s vs
63.4 s). The costs are 6 GB more memory than Ollama's Qwen4 (42 vs 36 GB peak
footprint), a release-candidate build, and an install that is not packaged
in Nix.

vllm-mlx loses everywhere with this checkpoint. It reuses no prefix (every
turn re-prefills 6.6K tokens in about 10.5 s) and decodes at 43 tok/s. Its
default engine rejects a second concurrent request, and `--continuous-batching`
accepts it but only splits the same ~46 tok/s between the two clients.

`OLLAMA_FLASH_ATTENTION=1` and `OLLAMA_KV_CACHE_TYPE=q8_0` change nothing on
the MLX runner. The server accepts them (its `server config` log line shows
`OLLAMA_FLASH_ATTENTION:true OLLAMA_KV_CACHE_TYPE:q8_0`), but the runner logs
the same `MLX request scheduler parallel=1 drafting=shared-verification
attention=per-request` line. Prefill, decode, cache reuse and footprint stay
within 5% of the defaults. The one outlier is qwen3.6's two-client aggregate
(85.2 vs 73.6 tok/s), which this run does not explain. The runner config is
identical, and with `parallel=1` the second request queues behind the first, so
three runs cannot separate a real effect from queue-order variance.

Strata 0.2.33 (Control and engine 0.1.83) is no faster than the 12/14
baseline, Strata 0.2.29 on the Balanced pack (146 tok/s prefill, 57.6 tok/s
decode). With MTP it prefills at 144 tok/s and decodes at 59.1 tok/s. The
2026-12-14 switch to the main engine on Metal did not change throughput,
because the MoE experts still run on the CPU. The engine log reports
`CPU expert kernels: the Strata quant layer (NEON)` and a 64-slot GPU expert
cache, but `expert tiers: GPU 0 hits` on all 39 requests of each run, so every
routed expert matmul ran on the CPU. Against today's other engines:

- Prefill is the weak point: 32K cold TTFT is 228.7 s, against 42.3 s for
  oMLX and 44.4 s for Ollama Qwen4 (5.4× and 5.2× slower).
- Decode matches Ollama Qwen4 (59.1 vs 57.8 tok/s) and trails oMLX
  (90.5 tok/s).
- Two clients get no more throughput than one (49.9 vs 51.3 tok/s aggregate).
- The warm turn-2 TTFT is 0.47 s, and both prefixes survive interleaving.
- The peak footprint is 15.2 GB, against 36–48 GB for the others, because the
  experts are memory-mapped from the pack instead of loaded.

DFlash2 runs on Metal in this release and was stable: 39 requests, no errors,
both tool calls ok. It replaces MTP rather than adding to it
(`no MTP layer is loaded`), and it is slower: 50.3 vs 59.1 tok/s decode, with
60% vs 74% of drafted tokens accepted (sum of the per-request
`drafts accepted` lines). Keep MTP, the default.

## Results

Medians of 3 runs. Every config ran with production Ollama idle (no model
loaded before or after each run), and thinking was off in all of them
(0 reasoning characters).

| Config                                                              | Cold 8K TTFT s (tok/s) | Cold 32K TTFT s (tok/s) | Agent turn 1 TTFT s / decode tok/s | Warm turn 2 TTFT s | Interleaved turn 2 TTFT s (A / B) | Decode 1 client tok/s | Decode 2 clients aggregate (per stream) | 2-client rejected | Agent turns ending in tool call | Peak RSS / footprint GB | Min free % | Tool call OpenAI / Anthropic |
| ------------------------------------------------------------------- | ---------------------- | ----------------------- | ---------------------------------- | ------------------ | --------------------------------- | --------------------- | --------------------------------------- | ----------------- | ------------------------------- | ----------------------- | ---------- | ---------------------------- |
| oMLX 0.8.6rc2 Qwen4 MLX-4bit SSD+8GB hot cache                      | 10.7 (773)             | 42.33 (778)             | 7.47 / 90.49                       | 0.62               | 0.6 / 0.57                        | 73.77                 | 88.97 (51.11)                           | 0                 | 0                               | 19.8 / 42.0             | 31         | ok / ok                      |
| vllm-mlx 0.6.0 Qwen4 MLX-4bit (simple engine)                       | 13.1 (632)             | 51.42 (640)             | 10.23 / 42.94                      | 10.55              | 10.01 / 10.0                      | 44.73                 | 45.42 (47.89)                           | 1                 | 0                               | 11.0 / 38.0             | 29         | ok / ok                      |
| vllm-mlx 0.6.0 Qwen4 MLX-4bit --continuous-batching --ssd-cache-dir | 13.05 (635)            | 51.42 (641)             | 10.18 / 42.57                      | 10.54              | 10.07 / 10.04                     | 45.4                  | 47.89 (25.17)                           | 0                 | 0                               | 9.0 / 44.0              | 18         | ok / ok                      |
| Ollama 0.40.22 qwen4:35b-a3b-nvfp4                                  | 11.53 (715)            | 44.38 (739)             | 8.47 / 57.75                       | 0.22               | 0.24 / 0.24                       | 55.59                 | 58.47 (62.9)                            | 0                 | 1                               | 25.9 / 36.0             | 41         | ok / ok                      |
| Ollama 0.40.22 qwen4:35b-a3b-nvfp4 FA+q8_0 KV                       | 11.33 (728)            | 44.34 (740)             | 8.77 / invalid¹                    | 0.23               | 0.25 / 0.22                       | 55.39                 | 57.62 (61.37)                           | 0                 | 3                               | 27.8 / 35.0             | 50         | ok / ok                      |
| Ollama 0.40.22 qwen3.6:35b-mlx                                      | 9.84 (836)             | 63.38 (517)             | 7.41 / 88.62                       | 0.48               | 0.49 / 0.49                       | 81.71                 | 73.6 (78.63)                            | 0                 | 0                               | 21.5 / 48.0             | 20         | ok / ok                      |
| Ollama 0.40.22 qwen3.6:35b-mlx FA+q8_0 KV                           | 10.0 (823)             | 62.46 (525)             | 7.43 / 87.73                       | 0.49               | 0.5 / 0.51                        | 81.73                 | 85.15 (91.81)                           | 0                 | 0                               | 21.8 / 46.0             | 20         | ok / ok                      |
| Strata 0.2.33 (engine 0.1.83) Qwen4 Balanced v2, MTP (default)      | 57.1 (145)             | 228.74 (144)            | 43.87 / 59.08                      | 0.47               | 0.49 / 0.5                        | 51.3                  | 49.85 (56.75)                           | 0                 | 0                               | 11.0 / 15.2             | 42         | ok / ok                      |
| Strata 0.2.33 (engine 0.1.83) Qwen4 Balanced v2, DFlash2            | 56.11 (148)            | 224.65 (147)            | 43.2 / 50.28                       | 0.47               | 0.48 / 0.48                       | 44.88                 | 42.31 (47.1)                            | 0                 | 0                               | 11.0 / 15.2             | 44         | ok / ok                      |

¹ Ollama ignored `tool_choice: "none"` in 3 of the 8 agent turns. A tool-call
turn arrives as one chunk, so its "decode" figure (992 tok/s) measures
nothing. This config's decode figure is the "Decode 1 client" column.

## What Each Column Measures

- **Cold 8K / 32K:** a unique nonce at the top of the prompt defeats every
  prefix cache. One probe request rescales the padding to the target token
  count, then 3 measured runs follow.
- **Agent turn 1 / warm turn 2:** the agent-bench turn pair: a system prompt
  of repository files plus three tool definitions, then a short follow-up on
  the same prefix. The first pair includes model load and is excluded.
- **Interleaved:** clients A and B each run turn 1, then A and B each run
  turn 2. A turn-2 TTFT under a second means both prefixes survived.
- **Decode 1 / 2 clients:** a 256-token answer to a short prompt with no
  tools. Aggregate is completion tokens divided by wall time; per stream is
  each client's own decode rate.
- **Memory:** RSS sums the server's process tree. Footprint is `top`'s MEM
  column, which, unlike RSS, includes Metal buffers, so read footprint. Min
  free % is the lowest `memory_pressure` reading during the run.
- **Tool call:** a streamed `read_file` call on `/v1/chat/completions` and on
  `/v1/messages`, checked for the tool name and a `path` argument.

## Comparability Caveats

- **Quantization differs.** The MLX engines served
  `unsloth/Qwen4-35B-A3B-MLX-4bit` (35.4 GB, affine 4/5/8-bit mix); Ollama
  served its own NVFP4 build (35 GB); Strata served its Balanced v2 pack. The two Qwen4 rows compare
  engine-plus-format pairs, as the table in
  [the llm-server design](../modules/llm-server/design.md) does.
- **oMLX uses MTP by default.** It enables Lightning MTP speculative decoding
  from the checkpoint's MTP head with no flag; the other engines ran without
  speculation.
- **Strata's footprint excludes its experts.** It memory-maps the expert
  pack, so those pages count as file cache, not footprint; Min free % still
  reflects them.
- **Prompt size.** The agent prompt is now about 6.6K tokens, not the ~9K the
  design table reports, because the context files have changed since. All
  rows here share the current prompt. oMLX omits the tool definitions from the
  prompt when `tool_choice` is `none` (6323 vs 6571 tokens), so compare its
  prefill by tok/s, not by TTFT.
- **Thinking off differs by engine.** Qwen4's chat template rejects
  `reasoning_effort: "none"`. vllm-mlx then silently renders only the last
  user message, dropping the system prompt, so the MLX engines get `off` and
  Ollama gets `none`. engine-bench stops a run when the agent prompt reaches
  the model as fewer than 3000 tokens.

## Setup

- **Model:** `unsloth/Qwen4-35B-A3B-MLX-4bit`, snapshot
  `ee9d210744422f9c29214c69ad16ac2f13e0b115`, in the Hugging Face cache.
  Neither engine runs its bundled Python files (no `auto_map`).
- **vllm-mlx:** 0.6.0 (mlx 0.32.5, mlx-vlm 0.8.5) from PyPI in a uv venv.
  mlx-lm has no `qwen4_moe` yet
  ([mlx-lm #2140](https://github.com/ml-explore/mlx-lm/pull/2140) is open), so
  both MLX engines load the checkpoint through mlx-vlm.
- **oMLX:** 0.8.6rc2 (mlx 0.32.5, its vendored Qwen4-Exp) from the GitHub
  release wheel in a uv venv. 0.8.5, the last non-rc release, pins an mlx-vlm
  without Qwen4.
- **Strata:** 0.2.33 (released 2026-12-16), Control and engine 0.1.83
  (`0.1.83-macos-arm64-metal`), installed with `strata update --yes
--no-control` from the signed feed into an isolated data directory. Model:
  `strata-engine/Qwen4-35B-A3B-Strata`, snapshot
  `7075570aadec5c33168c9295521d032bc2b83c48`, `Qwen4-35B-A3B-Balanced.strata`
  v2 (sha256 `8f2ee55f…`, 22.6 GB) with `Qwen4-35B-A3B-PLE-Q4.gguf` and
  `Qwen4-35B-A3B-MTP.strata`. On Metal, Control converts the pack to a dense
  GGUF plus expert pack and runs the main `strata` binary from the
  `strata-q4-lite` component. The DFlash2 drafter is
  `RadixArk/Qwen4-35B-A3B-Dflash2`, packed by Strata as q4_0-selq4. The two
  run configs are Strata's own launch config with `"drafting": "off"` (MTP,
  `--spec 2`) or `"dflash2"` (`--spec 4`, `--draft-fallback none`).
- **Ollama:** the host's 0.40.22 binary, run as a second server on the same
  model store with production's environment.

Each config was started by `engine-bench.py --serve` on a spare port and the
whole process tree was stopped afterwards. Ollama configs add
`--env OLLAMA_FLASH_ATTENTION=1 --env OLLAMA_KV_CACHE_TYPE=q8_0` for the
FA+q8_0 rows:

```bash
B=.agents/skills/smoke-test-llm-server/scripts/engine-bench.py
SNAP=~/.cache/huggingface/hub/models--unsloth--Qwen4-35B-A3B-MLX-4bit/snapshots/ee9d210744422f9c29214c69ad16ac2f13e0b115

python3 $B --out results.jsonl --server-log ollama.log --reasoning-effort none \
  --label "Ollama 0.40.22 qwen4:35b-a3b-nvfp4" --base http://127.0.0.1:18434 --model qwen4:35b-a3b-nvfp4 \
  --serve "ollama serve" --env OLLAMA_HOST=127.0.0.1:18434 --env OLLAMA_MODELS=/Users/ccycle/Library/Caches/llama.cpp \
  --env OLLAMA_CONTEXT_LENGTH=262144 --env OLLAMA_KEEP_ALIVE=3600s --env OLLAMA_MAX_LOADED_MODELS=1 \
  --env OLLAMA_NO_CLOUD=1 --env OLLAMA_NOPRUNE=1

python3 $B --out results.jsonl --server-log vllm.log --reasoning-effort off \
  --label "vllm-mlx 0.6.0 (simple engine)" --base http://127.0.0.1:18435 --model qwen4-mlx \
  --serve "vllm-mlx serve $SNAP --served-model-name qwen4-mlx --host 127.0.0.1 --port 18435 \
    --enable-auto-tool-choice --tool-call-parser qwen3_coder --reasoning-parser qwen3"
# continuous batching row: append --continuous-batching --ssd-cache-dir /tmp/llmbench/vllm-ssd to --serve

mkdir -p /tmp/llmbench/omlx-models && ln -sfn $SNAP /tmp/llmbench/omlx-models/Qwen4-35B-A3B-MLX-4bit
python3 $B --out results.jsonl --server-log omlx.log --reasoning-effort off \
  --label "oMLX 0.8.6rc2" --base http://127.0.0.1:18436 --model Qwen4-35B-A3B-MLX-4bit \
  --serve "omlx serve --model-dir /tmp/llmbench/omlx-models --no-hf-cache --base-path /tmp/llmbench/omlx-home \
    --host 127.0.0.1 --port 18436 --paged-ssd-cache-dir /tmp/llmbench/omlx-ssd --hot-cache-max-size 8GB"

S=/tmp/llmbench/strata
python3 $B --out results.jsonl --server-log strata.log --reasoning-effort off \
  --label "Strata 0.2.33 (engine 0.1.83) Qwen4 Balanced v2, MTP (default)" \
  --base http://127.0.0.1:18437 --model qwen4-35b-a3b-balanced \
  --serve "$S/control/bin/strata serve --config $S/run-mtp.json --host 127.0.0.1 --port 18437" \
  --env XDG_CONFIG_HOME=$S/xdg/config --env XDG_DATA_HOME=$S/xdg/data \
  --env XDG_STATE_HOME=$S/xdg/state --env XDG_CACHE_HOME=$S/xdg/cache \
  --env STRATA_DATA_DIR=$S/data --env STRATA_ENGINE=$S/engine/strata \
  --env STRATA_SETTINGS_FILE=$S/xdg/config/strata/settings.json
# DFlash2 row: run-dflash2.json instead of run-mtp.json

python3 $B --out results.jsonl --report
```
