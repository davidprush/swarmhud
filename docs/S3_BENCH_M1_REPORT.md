# S3 benchmarks on BotMachine (MacBook Air M1, 16 GB): Qwen3.5-4B, MLX vs llama.cpp

Run: Thu Dec 17, 2026, 03:17:15 to 03:48:35 EST (31 min 20 s; hard deadline set at 37 min, not hit), one job under
`/Users/grokbot/bin/bm-gate --whole s3-bench-m1` (nice 5 from bm-gate). Runner: `tools/s3_bench_m1.py`; tables: `tools/s3_bench_m1_report.py`.
Raw data: `golden/verify/s3_bench/` (progress.jsonl written after every case, raw_results.json rewritten after every case, server logs, pre.txt, post.txt).
Only measured numbers are reported. Nothing here is a guarantee, and no defaults were changed.

## Before the run ("Minecraft first")
* Minecraft: none of the servers was running. The Docker socket was absent, so all three servers were down, and the watchdog's last line was `2026-12-14 12:37:41 EST WARNING docker not reachable; waiting`. Only `panel_gate.py` (pid 33935) was up. Nothing to yield to, and nothing on Minecraft was started, stopped or paused.
* bm-gate status was 4/4 slots free and the exclusive lock was free. load1 was 1.38 and swap 0.00 MB. 0 stray mlx/llama/swarmhud processes. MANIFEST 24/24 OK.

## What was tested
| item | value |
|---|---|
| MLX weights | mlx-community/Qwen3.5-4B-MLX-4bit, snapshot 32f3e8ec..., model.safetensors 3,034,300,695 B (affine 4-bit, group 64), blob 5fb9acd0...cb2db |
| llama.cpp weights | unsloth/Qwen3.5-4B-MTP-GGUF, Qwen3.5-4B-IQ4_XS.gguf 2,642,012,480 B, blob b44dc5ed...9ad2 (has the MTP head; it is unused unless --spec-type draft-mtp) |
| same weights? | Same base model (Qwen3.5-4B) and same tokenizer, but **not byte-identical quants**: MLX affine 4-bit and GGUF IQ4_XS. Neither engine can load the other's format. No other 4B quant is on BotMachine. |
| MLX runtime | mlx 0.32.5, mlx-metal 0.32.5, mlx-lm 0.32.2: `mlx_lm server --model mlx-community/Qwen3.5-4B-MLX-4bit --host 127.0.0.1 --port 18430` (default LRU prompt cache ON, no draft model, BF16 KV) |
| llama.cpp runtime | llama-server b13385 (1.2.0-dev, commit 451ada150): `-ngl 99 -c 262144 -fa on -ctk q4_0 -ctv q4_0 --jinja --no-webui -np 1` on 127.0.0.1:18431 (cache_prompt true, no speculative decoding) |
| method | One engine at a time. Streamed /v1/chat/completions, temperature 0, seed 42, `chat_template_kwargs.enable_thinking` false/true. llama.cpp prefill and decode come from the server's timings, with a client wall-clock cross-check. mlx_lm.server has no timings, so for MLX prefill = (prompt - cached) / TTFT and decode = (completion - 1) / (last - first token time). Memory was sampled every second (ps RSS, vm_stat wired+active+compressed = "sys used") and every 3 s (`footprint`). MLX's Metal buffers appear in footprint, not RSS. llama.cpp's mmapped GGUF appears in RSS, not footprint, so compare engines on **sys used**. Swap came from `sysctl vm.swapusage`. Thermal state came from `pmset -g therm`. Strata and the 9B were not touched. |

## Headline (raw numbers; full tables below)
| metric | MLX 4-bit | llama.cpp IQ4_XS |
|---|---|---|
| prefill tok/s, 4K cold (OFF / ON) | 180.96 / 180.85 | 203.05 / 207.35 |
| decode tok/s, 4K (OFF / ON) | 18.01 / 18.35 | 17.07 / 17.81 |
| prefill tok/s, 32K cold | 150.34 (TTFT 217.7 s) | 156.66 (TTFT 208.9 s) |
| decode tok/s, 32K (OFF / ON) | 14.11 / 13.94 | 10.75 / 10.77 |
| 32K thinking ON, same document right after OFF (prompt cache) | 0 of 32,721 tokens reused, TTFT 217.8 s | 32,719 of 32,721 reused, TTFT 0.20 s |
| peak sys used / process footprint at 32K | 14,176.8 MB / 10,240 MB | 11,030.2 MB / 3,158 MB (RSS 5,634 MB) |
| swap delta, every case | 0.0 MB | 0.0 MB |
| longest context | 32K filled (32,723 tokens). Not probed higher: MLX allocates KV lazily, and a 64K fill did not fit the time cap. | Started with `-c 262144` (model max) and q4_0 KV, with no failure. Filled to 32K only. The longer fill was skipped by the deadline guard (16,384 tokens of time left at the measured rate). |
| quant eval, 8 prompts (OFF / ON) | 6/8 / 6/8 | 7/8 / 5/8 |
| sustained 10 min (~1K-token prompts, 256 new tokens) | 43 requests, 599.4 s, 0 errors; minute medians prefill 180.94-181.75, decode 19.06-19.17; drift decode +0.26 %, prefill -0.06 %; peak footprint 4,678 MB; swap 0; no thermal warning | **not run**: 300 s were left after the matrix and eval, and a full 10 minutes did not fit |
| speculative decoding (optional) | n/a. No compatible draft path: mlx-lm 0.32.2 requires a trimmable cache, and Qwen3.5 uses ArraysCache (S3 report §4). Not re-run. | MTP self-draft at 4K: acceptance 72/159 = 0.453, decode 16.18 tok/s, prefill 184.72 tok/s (run with -c 8192, so the context is not identical to the -c 262144 baseline) |

## Recommendation (the data supports these; nothing was changed)
1. **Keep MLX as the default engine on the 16 GB tier.** Decode is 31 % faster at 32K (14.11 vs 10.75) and 5.5 % faster at 4K (18.01 vs 17.07), and it held flat for 10 minutes (+0.26 % drift, 0 swap, no thermal warning). llama.cpp prefills 12 % faster at 4K and 4 % faster at 32K. The S3 numbers from Dec 16 said the same, and this run had no contention.
2. **Keep thinking OFF as the default.** With a 512-token cap, thinking ON scored no better (MLX 6/8 to 6/8, llama.cpp 7/8 to 5/8). It truncated 2 MLX and 3 llama.cpp answers and spent 283-512 tokens (about 15-27 s) per answer.
3. **Keep speculative decoding / MTP off.** The measured MTP acceptance was 0.453. Decode was 16.18 tok/s against 17.07 without it, and prefill was 184.72 against 203.05.
4. **Keep prompt caching ON, but do not count on MLX reusing a shared long prefix for Qwen3.5.** mlx-lm 0.32.2 reused 0 tokens when the same 32K document came back with a different ending (thinking toggle). llama.cpp reused 32,719 tokens (TTFT 0.20 s against 208.9 s). Reuse of an exact multi-turn prefix on MLX was measured earlier (S3 §4, 28.8x). A possible later opt-in (not a default change): route repeated long-document asks to llama.cpp.
5. **Context on the 16 GB tier: 32K is the largest measured working size.** At 32K, MLX reached 14.2 GB sys used out of 16 GB, with no swap. A 32K prefill takes about 3.5-3.6 minutes on either engine. Nothing above 32K was filled, so the data does not support advertising more than 32K on MLX. llama.cpp with q4_0 KV loads with the full 262,144 window, but its speed at that length is unmeasured.
6. **Keep the canonical Doctor fix fixture.** The 4B failed the tps_bar fix in all 4 configurations (OFF: `(x / 2500) * 100` on MLX and `x / 25 * 10` on llama.cpp; ON: truncated at 512 tokens). This supports the S7 rule against live model codegen.

## Caveats
* The quants are not identical (affine 4-bit vs IQ4_XS), so quality differences mix engine and quant. An 8-prompt eval only shows coarse breakage. Differences of one prompt are noise.
* llama.cpp's thinking-ON eval prompts reused the cached prompt prefix from the OFF pass (cached = prompt - 2). Their prefill tok/s values (about 20) are not cold prefill and should not be quoted as such. Their decode values are valid.
* Context cases capped new tokens at 128 (OFF) and 256 (ON). Most ended on `length`. MLX 32K OFF stopped by itself at 98 tokens.
* Peak "sys used" is system-wide (it includes macOS and the runner), not per process.
* Not measured in this run: llama.cpp 10-minute sustained speed, contexts filled above 32K on either engine, and MLX speculative decoding.

## Teardown
Finished at 03:48:35 EST. post.txt (03:53:17 EST): 0 stray mlx/llama/swarmhud processes, no listener on 18430/18431, swap 0.00 MB, bm-gate slots free, `golden/s2_locked/MANIFEST.sha256` 24/24 OK, before and after. No defaults, HUD (OFF/[OFF]), goldens or STATUS.json were changed. No commits and no sudo. Files added: tools/s3_bench_m1.py, tools/s3_bench_m1_report.py, golden/verify/s3_bench/*, and this report.

## Full raw tables (generated from raw_results.json)
### Server starts

| engine | ready | load s | args (tail) | peak footprint MB at load |
|---|---|---|---|---|
| mlx | True | 3.34 | server --model mlx-community/Qwen3.5-4B-MLX-4bit --host 127.0.0.1 --port 18430 | - |
| llamacpp | True | 5.39 | --host 127.0.0.1 --port 18431 -ngl 99 -c 262144 -fa on -ctk q4_0 -ctv q4_0 --jinja --no-webui -np 1 | 115.0 |
| llamacpp_mtp | True | 3.31 | --host 127.0.0.1 --port 18431 -ngl 99 -c 8192 -fa on -ctk q4_0 -ctv q4_0 --jinja --no-webui -np 1 --spec-type draft-mtp | - |

### Context matrix (prefill and decode measured separately)

| engine | ctx | thinking | cache | prompt tok | cached tok | evaluated tok | prefill tok/s | decode tok/s | gen tok | finish | TTFT s | wall s | client prefill / decode tok/s | peak RSS MB | peak footprint MB | peak sys used MB | swap before / peak / delta MB | timing source |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| mlx | 4K | OFF | cold | 4009 | 0 | 4009 | 180.96 | 18.01 | 128 | length | 22.154 | 29.22 | 180.96 / 18.01 | 2780.0 | 5536.0 | 10779.6 | 0.0 / 0.0 / 0.0 | client |
| mlx | 4K | ON | cold | 4011 | 0 | 4011 | 180.85 | 18.35 | 256 | length | 22.179 | 36.127 | 180.85 / 18.35 | 2780.2 | 5764.0 | 10841.3 | 0.0 / 0.0 / 0.0 | client |
| mlx | 32K | OFF | cold | 32723 | 0 | 32723 | 150.34 | 14.11 | 98 | stop | 217.661 | 224.62 | 150.34 / 14.11 | 2588.9 | 8947.0 | 13271.1 | 0.0 / 0.0 / 0.0 | client |
| mlx | 32K | ON | warm prefix (same document as thinking OFF) | 32721 | 0 | 32721 | 150.25 | 13.94 | 256 | length | 217.774 | 236.076 | 150.25 / 13.94 | 2591.9 | 10240.0 | 14176.8 | 0.0 / 0.0 / 0.0 | client |
| llamacpp | 4K | OFF | cold | 4009 | 0 | 4009 | 203.05 | 17.07 | 128 | length | 19.757 | 27.198 | 202.92 / 17.07 | 5195.6 | 2719.0 | 10528.1 | 0.0 / 0.0 / 0.0 | server |
| llamacpp | 4K | ON | cold | 4011 | 0 | 4011 | 207.35 | 17.81 | 256 | length | 19.362 | 33.684 | 207.16 / 17.81 | 5383.2 | 2907.0 | 10715.4 | 0.0 / 0.0 / 0.0 | server |
| llamacpp | 32K | OFF | cold | 32723 | 0 | 32723 | 156.66 | 10.75 | 128 | length | 208.903 | 220.724 | 156.64 / 10.75 | 5633.7 | 3158.0 | 11030.2 | 0.0 / 0.0 / 0.0 | server |
| llamacpp | 32K | ON | warm prefix (same document as thinking OFF) | 32721 | 32719 | 2 | 11.2 | 10.77 | 256 | length | 0.201 | 23.884 | 9.94 / 10.77 | 5633.9 | 3158.0 | 10960.2 | 0.0 / 0.0 / 0.0 | server |
| llamacpp_mtp | 4K | OFF | cold | 4009 | 0 | 4009 | 184.72 | 16.18 | 128 | length | 21.709 | 29.557 | 184.67 / 16.18 | 3071.2 | 466.0 | 7263.3 | 0.0 / 0.0 / 0.0 | server |
|  | spec-decode | | | | | | | | | | | | draft 159 accepted 72 = 0.453 | | | | | |

### Quant-quality eval (temperature 0, seed 42; same prompts and scorer on both engines)

| eval | mlx think OFF | mlx think ON | llamacpp think OFF | llamacpp think ON |
|---|---|---|---|---|
| tps_bar_fix | FAIL (24 tok, stop) | FAIL (512 tok, length) | FAIL (27 tok, stop) | FAIL (512 tok, length) |
| mul | PASS (4 tok, stop) | PASS (312 tok, stop) | PASS (4 tok, stop) | PASS (306 tok, stop) |
| word_math | PASS (4 tok, stop) | FAIL (512 tok, length) | PASS (4 tok, stop) | PASS (480 tok, stop) |
| code_fix | PASS (28 tok, stop) | PASS (120 tok, stop) | PASS (28 tok, stop) | FAIL (512 tok, length) |
| strict_json | PASS (18 tok, stop) | PASS (511 tok, stop) | PASS (18 tok, stop) | PASS (429 tok, stop) |
| needle | PASS (9 tok, stop) | PASS (417 tok, stop) | PASS (9 tok, stop) | FAIL (512 tok, length) |
| sort | PASS (17 tok, stop) | PASS (301 tok, stop) | PASS (17 tok, stop) | PASS (376 tok, stop) |
| count_r | FAIL (2 tok, stop) | PASS (316 tok, stop) | PASS (2 tok, stop) | PASS (283 tok, stop) |
| **score** | 6/8 | 6/8 | 7/8 | 5/8 |

### Sustained runs

**mlx**: planned 600 s, actual 599.4 s, 43 requests (~1K-token unique prompt, 256 max new tokens, thinking OFF), errors 0, full 10 min: True. Decode drift first->last minute: 0.26 %, prefill drift: -0.06 %. Peak footprint 4678.0 MB, peak sys used 8893.9 MB, swap delta 0.0 MB. Thermal at end: no thermal warning level recorded

| minute | requests | prefill tok/s (median) | decode tok/s (median) | peak footprint MB | swap peak MB |
|---|---|---|---|---|---|
| 1 | 5 | 181.45 | 19.08 | 4592.0 | 0.0 |
| 2 | 4 | 180.94 | 19.07 | 4678.0 | 0.0 |
| 3 | 4 | 181.66 | 19.17 | 4542.0 | 0.0 |
| 4 | 5 | 181.7 | 19.13 | 4614.0 | 0.0 |
| 5 | 4 | 181.18 | 19.13 | 4662.0 | 0.0 |
| 6 | 4 | 181.75 | 19.09 | 4665.0 | 0.0 |
| 7 | 5 | 181.46 | 19.16 | 4661.0 | 0.0 |
| 8 | 4 | 181.59 | 19.06 | 4632.0 | 0.0 |
| 9 | 4 | 181.09 | 19.12 | 4663.0 | 0.0 |
| 10 | 4 | 181.35 | 19.13 | 4574.0 | 0.0 |

### Skipped (deadline guard or not applicable)

- llamacpp sustained: skipped: 300s left, a full 10-min run does not fit
- llamacpp ctx_longest_fill: skipped: at the measured 32K rate 156.66 tok/s only ~16384 tokens fit in the time left

### Events

- 2026-12-17 03:17:15 EST (+0.5 s) MLX phase
- 2026-12-17 03:29:27 EST (+732.4 s) mlx sustained start, planned 600s
- 2026-12-17 03:39:26 EST (+1331.9 s) mlx sustained done: 43 iters in 599s, drift decode 0.26%
- 2026-12-17 03:39:27 EST (+1331.9 s) MLX stopped
- 2026-12-17 03:39:30 EST (+1335.1 s) llama.cpp phase
- 2026-12-17 03:39:35 EST (+1340.5 s) llama-server up with -c 262144
- 2026-12-17 03:48:00 EST (+1845.6 s) llama.cpp stopped

meta: started 2026-12-17 03:17:15 EST, ended 2026-12-17 03:48:35 EST, total 1880.7 s, gate whole:s3-bench-m1, deadline 03:54:15 EST, deadline_hit False, swap start/end 0.0/0.0 MB, llama ctx allocated 262144

## Supplemental run (Thu Dec 17, 2026, 03:57:54 to 04:17:20 EST)

Job: `/Users/grokbot/bin/bm-gate --whole s3-bench-m1-supp`, runner `tools/s3_bench_m1_supp.py` (same helpers, prompts, ports, flags and models as the main run). The script cap was 33 min and was not hit. Minecraft and Docker were not touched. Data: `golden/verify/s3_bench/supp_progress.jsonl`, `supp_raw_results.json`, `supp_llama_server.log`, `supp_run.log`, `supp_pre.txt`, `supp_post.txt`.
Only measured numbers are reported. Nothing here is a guarantee, and no defaults were changed.

### 1. llama.cpp 10-minute sustained run (same method as MLX: ~1K-token unique prompt, 256 max new tokens, thinking OFF, cache_prompt true)
47 requests in 598.3 s, 0 errors, full 10 min: True. Decode drift first->last minute: **+0.31 %**, prefill drift: **-0.31 %**. Peak RSS 8,498.7 MB, peak footprint 10,240 MB, peak sys used 14,055.7 MB. **Swap went from 0.00 to 3,459.62 MB** during the run. Thermal at end: no thermal warning level recorded.

| minute | requests | prefill tok/s (median) | decode tok/s (median) | peak footprint MB | swap peak MB |
|---|---|---|---|---|---|
| 1 | 5 | 209.65 | 19.28 | 3355.0 | 0.0 |
| 2 | 5 | 209.48 | 19.29 | 4158.0 | 0.0 |
| 3 | 5 | 208.77 | 19.28 | 4909.0 | 0.0 |
| 4 | 5 | 208.33 | 19.31 | 5714.0 | 0.0 |
| 5 | 5 | 208.56 | 19.30 | 6407.0 | 0.0 |
| 6 | 4 | 209.36 | 19.29 | 7231.0 | 401.62 |
| 7 | 4 | 208.06 | 18.70 | 7874.0 | 1555.12 |
| 8 | 5 | 208.26 | 19.13 | 8678.0 | 2095.06 |
| 9 | 5 | 208.70 | 19.18 | 9431.0 | 2749.38 |
| 10 | 4 | 209.01 | 19.34 | 10240.0 | 3459.62 |

* **Memory grew by about 160 MB per request** (footprint 2,712 MB after request 1, 10,240 MB after request 47). Every request was a new ~1K-token prompt, and `cached_tokens` was 0 each time. The likely cause is llama-server b13385's default prompt cache in RAM (`--cache-ram`, default 8192 MiB), which keeps the state of earlier prompts. This was not confirmed by changing the flag. In the MLX sustained run, footprint stayed flat at 4,467-4,678 MB and swap stayed 0.
* Speed stayed flat even while swapping: decode 18.63-19.34 tok/s.
* For comparison, the MLX 10-min run: 43 requests, prefill about 181, decode about 19.1, drift +0.26 % decode, peak footprint 4,678 MB, swap 0.

### 2. llama.cpp 64K fill (cold, thinking OFF, 128 max new tokens, `-c 262144`, q4_0 KV)
| prompt tok | cached | prefill tok/s | decode tok/s | TTFT s | wall s | gen tok | finish | peak RSS MB | peak footprint MB | peak sys used MB | swap before / peak / delta MB |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 65,477 | 0 | 121.24 | 7.40 | 540.073 | 557.234 | 128 | length | 5,717.9 | 10,240 | 14,060.5 (polled max 14,074.0) | 3,459.62 / 3,931.62 / +472.00 |

* The request completed, but it **started with 3,459.62 MB already swapped** from the sustained run, and swap peaked at 3,931.62 MB. So this is a 64K result measured under swap pressure, not from a clean 0-swap start.
* TTFT was 540 s, about 9 minutes for the prefill. Prefill was 121.24 tok/s, against 156.66 at 32K and 203.05 at 4K.

### 3. MLX 64K fill (guarded): **does not fit**, skipped by the pre-check, not attempted
* The supplemental job stopped with `IndexError` at 04:17:20 EST, before its own pre-check (see the incident below). The pre-check was then run separately at 04:21:38 EST, with no model server running.
* Pre-check numbers: swap used **727.19 MB** (not 0), system used 4,567.6 MB. Earlier MLX peaks: 4K OFF 10,779.6 MB, 32K OFF 13,271.1 MB, 32K ON 14,176.8 MB. Measured 4K->32K growth: 2,491.5 MB. The linear projection for 64K was 11,711.3 MB, under the 15,000 MB limit. That projection is a guard input only, not a measurement.
* Rule: attempt only if swap is 0 MB and the projection is <= 15,000 MB. Swap was not 0, so the case was recorded as "does not fit" and MLX was not started. The leftover swap comes from the llama.cpp sustained run, and no sudo or purge was used to clear it.

### Incident: main-run raw_results.json overwritten
* `tools/s3_bench_m1.py` writes `raw_results.json` and `progress.jsonl` through its module-level helpers. The supplemental runner imported it and called `start_server`, which overwrote `golden/verify/s3_bench/raw_results.json` at 03:57:57 EST. It also appended one `server_start` line to `progress.jsonl`.
* `raw_results.json` was rebuilt from `progress.jsonl`: all 43 cases, 32 eval scores, 3 server starts, skips, events and the MLX sustained summary. The per-minute MLX sustained table was rebuilt from the `sustained_iter` lines. The original `meta` block could not be recovered; it is still quoted in the "meta:" line below. Regenerating the tables gives the original `tables.md`, except minute 4 peak footprint (4,642 vs 4,614 MB, a different window) and the meta line.
* The overwritten file is kept as `raw_results.supp_overwrite.json`.

### Later, opt-in, benchmark first (not built)
* **llama.cpp prompt reuse for repeated long documents.** At 32K, llama.cpp reused 32,719 of 32,721 tokens (TTFT 0.20 s against 208.9 s cold). Before any opt-in, benchmark it on BotMachine. Measure reuse hit rate and TTFT on repeated documents, and the RAM cost of the prompt cache over time, including `--cache-ram` limits, since the sustained run grew about 160 MB per new prompt and swapped.

### Supplemental teardown
supp_post.txt (04:22:20 EST): 0 stray mlx/llama/swarmhud processes, 0 listeners on 18430/18431, `golden/s2_locked/MANIFEST.sha256` 24/24, bm-gate slots free. **Swap is still 727.19 MB** (it was 0.00 MB before the run) and was left for macOS to reclaim. HUD stays OFF/[OFF]. No defaults, goldens or STATUS.json were changed. No commits and no sudo.

### Fix to the supplemental runner (Dec 17, 2026, about 04:25 EST; benchmark not re-run)
* `tools/s3_bench_m1_supp.py` was fixed so it writes only to its own supplemental output files (`supp_progress.jsonl`, `supp_raw_results.json`, `supp_*_server.log`). It redirects the imported `s3_bench_m1` helpers `progress()` and `save()` (which `start_server()` calls) to the supplemental files. It also refuses, with `PermissionError`, any write, rename or delete of `raw_results.json`, `raw_results.json.tmp` or `progress.jsonl`.
* The `IndexError` came from the same path: the pre-check read the `raw_results.json` that had just been overwritten. The pre-check now falls back to `progress.jsonl` (read-only) and records MLX 64K as "does not fit" instead of crashing if the main-run inputs are missing.
* Checks: `py_compile` OK. ruff and pyflakes are not installed. A static grep shows the only writes go to `supp_*` files, and the main-run files are only opened read-only. An import-only guard test confirmed that writes/appends to `raw_results.json` and `progress.jsonl` and a replace onto `raw_results.json` are blocked, and that `B.progress()` goes to the supplemental files. `raw_results.json` and `progress.jsonl` hashes were unchanged.
* Side effect of that guard test: the redirected `B.progress()` call appended one `helper_server_start` test line to `supp_progress.jsonl` and rewrote `supp_raw_results.json` with an empty result set. `supp_raw_results.json` was rebuilt from `supp_progress.jsonl` (2 cases, the llama.cpp sustained summary, events, pre-check). Its original `meta` block is lost but is quoted in this section (started 03:57:54, ended 04:17:20, total 1166.0 s, swap start 0.0 MB, swap end 743.19 MB). The empty overwritten copy is kept as `supp_raw_results.guardcheck_overwrite.json`, and the test line stays in `supp_progress.jsonl`. The pre-fix script is kept as `tmp/s3_bench_m1_supp.before_fix.py`.
