# GPU Wired Limit Design

## Purpose

Cap how much unified memory the GPU may wire (`iogpu.wired_limit_mb`) so a large local model cannot squeeze macOS and the always-on services into swap.

## Why the Option Is a Reserve, Not a Limit

The constraint that matters is how much memory stays outside the GPU budget for macOS, OrbStack, and the containers, so `reservedMB` states that and the daemon subtracts it from `hw.memsize` at boot.
The same reserve stays correct if the host's RAM changes; a fixed limit would not.

## Why 16 GiB on mac-mini-m4-pro

Measured on 2026-12-17 (64 GiB host, Ollama idle):

| Measurement                                      | Source                                | Value                |
| ------------------------------------------------ | ------------------------------------- | -------------------- |
| Default GPU budget with `iogpu.wired_limit_mb=0` | Metal `recommendedMaxWorkingSetSize`  | 53084 MiB (51.8 GiB) |
| Memory in use, 7-day minimum                     | Prometheus `active+wired+compressed`  | 15.06 GiB            |
| Memory in use, 7-day median / maximum            | same                                  | 28.05 / 53.02 GiB    |
| Wired memory, 7-day maximum (model loaded)       | `node_memory_wired_bytes`             | 35.15 GiB            |
| Swap in use, 7-day maximum                       | `node_memory_swap_used_bytes`         | 5.86 GiB             |
| OrbStack VM memory cap / current RSS             | `orb config show`, `ps`               | 16 GiB / 5.75 GiB    |
| All containers combined                          | `docker stats`                        | about 2.1 GiB        |
| Largest catalog model on disk                    | `ollama list` (`qwen4:35b-a3b-nvfp4`) | 35 GB                |

The macOS default leaves about 12 GiB outside the GPU budget, below the 15 GiB the host uses with no model loaded and no GPU pressure, and the host already reaches swap at peak.
A 16 GiB reserve (limit 48 GiB) covers that floor, and the largest observed wired total (35 GiB) still fits with 13 GiB to spare, so the current catalog loses nothing.
Raising the limit above the default was rejected: no catalog model needs it, and the extra pages would come out of the services' share.

## Why `iogpu.wired_lwm_mb` Is Not Set

The host runs with `iogpu.dynamic_lwm=1`, and nothing measured shows the wired collector reclaiming too early or too late, so there is no number to choose.

## Constraints

- The sysctl does not survive a reboot, which is why a `RunAtLoad` launchd daemon sets it.
- Disabling the module removes the daemon but leaves the current value until reboot; `sudo sysctl iogpu.wired_limit_mb=0` restores the macOS default at once.
