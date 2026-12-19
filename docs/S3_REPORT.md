# SwarmHUD S3 report: runtime engines

Date: 2026-12-16 (all times EST). Host: BotMachine (MacBook Air M1, 16 GB, macOS 27.2), user grokbot.
All heavy runs went through bm-gate in plain slots under nice -n 10. No sudo, no brew, nothing outside the project folder.

## 1. Installed versions (user-level, in the project folder)

| Component | Version | Where |
|---|---|---|
| mlx / mlx-metal | 0.32.5 | runtimes/mlx/venv (uv, Python 3.13.18) |
| mlx-lm | 0.32.2 (newest on PyPI today; no 0.32.x beyond this) | same venv |
| transformers / huggingface_hub / tokenizers | 5.27.1 / 2.7.0 / 0.23.3 | same venv |
| llama.cpp | prebuilt b13385 macos-arm64 (version 1.2.0-dev, commit 451ada150), tarball sha256 7452697d...6454d25 | runtimes/llamacpp/llama-b13385 |
| Strata | not installed (OFF by default; needs 24 GB or more RAM) | adapter + mock tests only |

Disk: 607 Gi free before the downloads, 594 Gi after. venv 402 MB, llama.cpp 61 MB, models/hf about 11 GB.

## 2. Models (HF repo names checked with the HF API; stored in models/hf, HF_HOME)

| Repo | Revision | Size (API) | On disk |
|---|---|---|---|
| mlx-community/Qwen3.5-4B-MLX-4bit | 32f3e8ecf6 | 3,061,132,920 B | 2.85 GiB |
| mlx-community/Qwen3.5-9B-4bit | 8b2b98c00a | 5,977,073,303 B | 5.57 GiB |
| mlx-community/Qwen3.5-0.8B-MLX-4bit (draft for the speculative test) | - | 652,031,020 B | 0.61 GiB |
| unsloth/Qwen3.5-4B-MTP-GGUF, Qwen3.5-4B-IQ4_XS.gguf (has MTP head) | - | 2,642,012,480 B | 2.46 GiB |

## 3. MLX A/B: 4B against 9B (job j20261216-171408-27fb2a, 17:14-17:25)

Method: tools/s3_bench.py (mlx_lm.stream_generate), greedy, one fixed 1059-token prompt, at most 128 new tokens,
1 warm-up and then 3 measured runs per model. Prompt and generation tok/s come from mlx-lm's own counters. Peak memory is
mx.get_peak_memory(). Thermals come from `swarmhud --dump-telemetry` sampled every second during the runs. Swap was 0 before and after.

| Metric | Qwen3.5-4B-MLX-4bit | Qwen3.5-9B-4bit |
|---|---|---|
| load time | 1.95 s | 3.22 s |
| active memory after load | 2.368 GB | 5.038 GB |
| prompt tok/s (3 runs) | 179.55 / 180.79 / 180.72 | 93.09 / 94.66 / 95.33 |
| generation tok/s (3 runs) | 22.81 / 22.89 / 22.80 (128 tok) | 12.02 / 12.09 / 12.90 (118 tok) |
| peak memory | 3.487 GB | 6.166 GB |
| GPU temp mean / max | 60.8 / 65.98 C | 67.6 / 74.16 C |
| GPU busy | 99.8 % | 99.9 % |
| macOS thermal level max | 0 (nominal) | 0 (nominal) |

**Recommendation for the 16 GB tier: keep Qwen3.5-4B-MLX-4bit as the default.** It is about 1.9x faster in both prefill and decode,
uses about 2.7 GB less peak memory, and runs about 8 C cooler. The 9B fits with no swap, but it is half as fast and leaves less room on a shared
16 GB machine, so it should be an on-demand option. Answer quality was not scored in this stage.

## 4. Speculative decoding, MTP and prompt caching

* **MLX speculative (draft Qwen3.5-0.8B):** fails for both models in mlx-lm 0.32.2 with
  `ValueError: Speculative decoding requires a trimmable prompt cache (got {'ArraysCache'})`. Qwen3.5's linear-attention layers
  use a non-trimmable ArraysCache, so this is **not possible yet. It stays disabled.**
* **MLX MTP:** not available. mlx-lm 0.32.2's qwen3_5 sanitize() drops the `mtp.*` weights. **It stays disabled.**
* **llama.cpp MTP** (b13385 `--spec-type draft-mtp`, Qwen3.5-4B IQ4_XS, -ngl 99, -c 8192, -fa on; 3 runs, 1059-token prompt, 128 max):

| Config | prompt tok/s | gen tok/s | draft acceptance | peak RSS | GPU max |
|---|---|---|---|---|---|
| base (f16 KV) | 185.06 / 206.63 / 208.80 | 19.66 / 19.59 / 19.68 | - | 3135 MiB | 73.8 C |
| q4_0 KV | 173.21 / 208.19 / 209.24 | 18.82 / 19.19 / 19.17 | - | 2992 MiB | - |
| MTP | 179.65 / 185.40 / 186.03 | 21.52 / 21.53 / 21.42 | 77/147 = 0.52 | 3357 MiB | 74.4 C |
| MTP + q4_0 KV | 188.88 / 188.32 / 188.26 | 22.80 / 22.84 / 22.94 | 80/123 = 0.65 | 3171 MiB | - |

  MTP measurably helps decode: +9.5 % with f16 KV and +19 % with q4_0 KV against the same KV type. Prefill costs about 10 % (not all of that
  is attributable to MTP: load rose to about 18.7 from other projects' jobs near the end, so the last configs may have run under contention).
  The adapter supports it. **Turning it on for the llama.cpp engine is a decision (see section 8).** It is off in code today.
* **Prompt caching, MLX** (tools/s3_cache_bench.py; token-exact reuse of the turn-1 KV cache for a 17-token follow-up; 3 reps; e2e job 17:34-17:38):
  4B: warm first token 0.222 s median against 6.397 s cold (28.8x). 9B: 0.345 s against 11.72 s (34.0x). The earlier s3_bench cache
  number was invalid (the re-rendered template did not match the cached prefix, so 0 tokens were reused) and was replaced by this one.
* **Prompt caching, llama.cpp:** with `cache_prompt: true` a repeated 1059-token prompt re-evaluates only 4 tokens (about 0.1 s against about 5 s).
  The cache was already warm from earlier runs, so this is a qualitative check, not a clean cold/warm A/B.

## 5. Engines behind the runtime trait

* `ModelRuntime` gains `engine_label()`; `RuntimeStats.engine` feeds the INFERENCE tag (SIM, or MLX / LLAMA.CPP / STRATA when live).
* `HttpEngine` (crates/runtime/src/engines.rs) talks to an OpenAI-compatible local server with streaming SSE. tok/s is the **real** figure:
  llama-server's `timings` when present (source "server"), otherwise measured from token arrival (source "stream").
* Default endpoints: MLX `mlx_lm.server` 127.0.0.1:18430; llama-server 127.0.0.1:18431 (GGUF, I-quants, `-ctk/-ctv q4_0`, `-fa on`);
  Strata 127.0.0.1:18432. Strata's own default is 8080, which clashes with SwarmHUD's 8080.
* Config: `--engine mlx|llamacpp|strata`, `--engine-url`, `--engine-model`, `--engine-chat PROMPT [--render OUT.json]`; env SWARMHUD_ENGINE,
  SWARMHUD_ENGINE_URL, SWARMHUD_ENGINE_MODEL, SWARMHUD_STRATA=1, STRATA_METAL_ARENA_GB, STRATA_METAL_KEEP_FREE_GB (the last two are passed to Strata).
* **Strata gate:** OFF unless SWARMHUD_STRATA=1, RAM of 24 GiB or more, and 40 GB or more free on /System/Volumes/Data (80 recommended). It is shown as
  "heavy: ~7-9 tok/s (upstream figure; not yet measured at 24 GB)". On BotMachine with SWARMHUD_STRATA=1 the gate refuses: `Strata disabled: Ram(16, 24)`.
* **No cloud calls:** `Endpoint::parse` accepts only http://127.0.0.1, localhost (mapped to 127.0.0.1 with no DNS), [::1], or unix:/abs paths.
  The test `no_cloud_calls_every_engine_endpoint_is_local` checks every default, rejects cloud URLs, and scans all non-test source for http(s) URLs.
* The swarm spreads requests across nodes; it does not split one model. **TB5 RDMA / MLX JACCL** (tensor-parallel across big Macs over Thunderbolt 5) is
  only noted as a future option for 64 GB+ TB5 machines. It is not built, and it does not apply to the M1/TB3 fleet.

### End-to-end through the Rust adapter (e2e_r2 job, 17:40-17:41)

| Engine | Listening socket (lsof) | prompt tok | gen tok | decode tok/s | TTFT |
|---|---|---|---|---|---|
| MLX (mlx_lm.server, 4B) | TCP 127.0.0.1:18430 (LISTEN) | 24 | 56 | 21.44 (stream) | 1.849 s (first request after start) |
| llama.cpp (IQ4_XS, q4_0 KV, no MTP) | TCP 127.0.0.1:18431 (LISTEN) | 24 | 66 | 19.69 (server) | 0.351 s |

The renders golden/png/s3/node01_huddy_128x40_live_{mlx,llamacpp}_pxplus-vga8x16.png show the INFERENCE tag MLX / LLAMA.CPP with the measured tok/s.
The first e2e run failed. MLX got an HTTP 404 because the adapter sent a repo id, and mlx_lm.server now gets "default_model". llama.cpp got a 503 while loading, and the script now waits for HTTP 200.

## 6. Verification (BotMachine, job j20261216-174134-b1eb51, finished 17:41:46)

build=0, test=0 (65 tests ok), lock_gate=0, clippy -D warnings=0, clippy_plain=0, renders=0, PxPlus coverage 0 missing.
Two failures along the way were fixed. Clippy flagged `items_after_test_module` in crates/telemetry. A mock-stream tok/s bound was too tight for a niced, loaded host; it is now an upper bound only.

## 7. Not done / known gaps

* The live TUI chat worker (streaming the reply into the chat pane) is compiled and is the same code path as --engine-chat, but it has not been driven interactively.
* The WTS/KV memory split is not reported by the engines, so the legend shows "WTS --G" in live mode.
* The model label in the HUD still reads "Qwen3-4B" (see the decisions).
* Strata was not run against a real server (no 24 GB Mac); it was tested with a mock only.

## 8. Decisions (answered 5:44 PM and 5:48 PM ET)

1. Rename to Qwen3.5-4B: approved by David at 5:48 PM ET, done (9.4).
2. llama.cpp MTP: re-measured at 4K and 32K; not a net e2e win, left out (9.1).
3. 9B: opt-in on 16 GB nodes, off by default (9.2).
4. Ports 18430/18431/18432: kept.


## 9. Follow-up after the checkpoint (decisions of 5:44 PM and the rename approved 5:48 PM ET, 2026-12-16)

### 9.1 llama.cpp MTP on/off, long prompts (CONTENDED: plain slot under nice)

The brief allowed bm-gate --whole only on a quiet machine. bm-gate status was polled about once a minute from 17:59 to 18:20 EST.
Other projects' jobs (b15-idle-b14-huddy, s32-refresh-s33, b16-desktop, b15-idle-b14-slate, b16-ro-loop, b16-a1-capture-r1, s32-diag2, b15-mkt-recap)
were running or queued the whole time, so --whole was never used. The fallback ran in a plain slot under nice -n 10 (job j20261216-182148-f8dc48),
so every number below is **contended**.

Method: tools/s3_mtp_bench.py, llama-server b13385, Qwen3.5-4B IQ4_XS GGUF (MTP head present), -ngl 99 -fa on, -np 1. cache_prompt=false, greedy,
max 128 generated tokens. 1 warm-up + 3 runs per config; medians shown. Prefill/decode tok/s from llama-server timings; end-to-end is the client's
wall time for the whole request. The prompt is a synthetic swarm log plus a question: 4067 tokens evaluated at 4K (-c 8192) and 32480 at 32K (-c 33792).

| Size | Config | prefill tok/s (3 runs) | decode tok/s (3 runs) | e2e s (3 runs) | median prefill / decode / e2e | draft acceptance |
|---|---|---|---|---|---|---|
| 4K | MTP off, q4_0 KV | 203.74 / 203.20 / 203.27 | 17.28 / 17.43 / 16.31 | 27.323 / 27.310 / 27.797 | 203.27 / 17.28 / 27.32 | - |
| 4K | MTP on, q4_0 KV | 181.60 / 178.31 / 178.54 | 24.51 / 24.69 / 24.48 | 27.581 / 27.957 / 27.971 | 178.54 / 24.51 / 27.96 | 0.902 |
| 4K | MTP off, f16 KV | 202.75 / 201.44 / 200.26 | 18.45 / 17.51 / 17.21 | 26.951 / 27.452 / 27.696 | 201.44 / 17.51 / 27.45 | - |
| 4K | MTP on, f16 KV | 183.25 / 184.45 / 183.33 | 27.31 / 27.48 / 27.99 | 26.852 / 26.678 / 26.727 | 183.33 / 27.48 / 26.73 | 0.858 |
| 32K | MTP off, q4_0 KV | 151.64 / 151.18 / 151.25 | 10.04 / 10.36 / 10.48 | 226.872 / 227.108 / 226.932 | 151.25 / 10.36 / 226.93 | - |
| 32K | MTP on, q4_0 KV | 108.01 / 105.52 / 102.52 | 9.94 / 10.02 / 9.82 | 313.522 / 320.514 / 329.780 | 105.52 / 9.94 / 320.51 | 0.648 |

Load averages (1/5/15 min): 4K job start 8.90 16.05 15.33, end 7.25 13.71 14.63 (18:26-18:34). 32K job start 7.38 13.52 14.55, end 1.94 3.42 6.20 (18:34-19:10).
Per-run load averages are in golden/verify/s3/mtp_4k_plain.json and mtp_32k_plain.json. For example, 1-min load ranged from 5.85 to 24.36 during the 4K runs.

**Decision: MTP is left out, not added as an opt-in.** With q4_0 KV there is no net end-to-end win at either size:
* 4K: decode is 42 % faster (17.28 -> 24.51), but prefill is 12 % slower, and e2e is 27.32 -> 27.96 s (+2.3 %).
* 32K: prefill is 30 % slower and decode is no faster (10.36 -> 9.94), so e2e is 226.93 -> 320.51 s (+41 %).
* f16 KV at 4K gained only 2.6 % e2e (27.45 -> 26.73 s).
The +19 % decode seen earlier was measured with a ~1K prompt, where decode is a large share of the time. At 4K and 32K, prefill dominates.

### 9.2 9B opt-in
SWARMHUD_MODEL_9B=1 in the node config makes the MLX adapter request mlx-community/Qwen3.5-9B-4bit, only on nodes with 16 GB or more RAM.
Off by default. An explicit SWARMHUD_ENGINE_MODEL wins. Test: nine_b_is_opt_in_on_16_gb_nodes_and_off_by_default. The HUD model label is unchanged by this.

### 9.3 Fixes
* **(a) CORE bar:** it follows the live sample. It shows "--" when the plot has no live samples (a one-off snapshot, as in the old --engine-chat render)
  or when the current snapshot has no reading. --engine-chat now samples telemetry every 0.5 s while generating and twice more after, so its render
  has a real history. Tests in crates/app/tests/core_bar.rs: core_bar_is_dashes_over_an_empty_plot, core_bar_is_dashes_when_the_current_reading_is_missing,
  core_bar_shows_the_live_sample. The live render now shows CORE 0 % when idle (renders/s3 live_mlx).
* **(b) System prompt:** DEFAULT_SYSTEM_PROMPT in crates/runtime/src/engines.rs is sent as the system message by every engine. It is node config:
  SWARMHUD_SYSTEM_PROMPT replaces it, and an empty value sends none. Test: default_system_prompt_is_factual_and_sent_from_node_config.
  Answers to "What is a SwarmHUD node?" (greedy, with the default system prompt):
  * MLX: "A SwarmHUD node is a single Apple Silicon Mac running a local text-based UI in the terminal. It hosts its own local AI model (via MLX or llama.cpp) and communicates with other nodes over a chain of Thunderbolt Bridge, Ethernet, and Wi-Fi, with all messages HMAC-signed. There is no cloud; all models, prompts, and data remain on the local Macs."
  * llama.cpp: "A SwarmHUD node is a single Apple Silicon Mac running a local text-based UI terminal interface. It executes its own local AI model (via MLX or llama.cpp) and communicates with other nodes over Thunderbolt Bridge, Ethernet, or Wi-Fi using HMAC-signed messages."
  Both are accurate. Neither mentions the Doctor/Witness/Owner roles or the repair slot in this answer, but neither is wrong.
* **(c) Interactive TUI chat** in a headless PTY (tmux, socket inside the project; tools/s3_tui_drive.sh, frames summarised by tools/s3_tui_frames.py,
  ANSI converted by tools/ansi_to_dump.py). The prompt "What is a SwarmHUD node?" was typed and submitted. The reply streamed in, and the INFERENCE
  tok/s updated live. The live rate is measured from token arrival, sampled about once a second. After the stream the badge went back to IDLE and
  the current rate to 0.0, while PEAK kept the measured figure.

  | Engine | INFERRING frames | live tok/s seen | reply chars over time | final |
  |---|---|---|---|---|
  | MLX | 8 | 19.5, 19.8 | 0, 3, 0, 0, 41, 126, 126, 216, 216, 299, 344 ... | IDLE, 0.0 tok/s, PEAK 19.7 |
  | llama.cpp | 7 | 17.4, 17.6, 17.8 | 0, 3, 0, 0, 72, 148, 148, 237, 237, 259 ... | IDLE, 0.0 tok/s, PEAK 17.8 |

  Test: tok_s_updates_while_streaming_and_returns_to_idle.
  Renders: golden/png/s3/node01_huddy_128x40_tui_{mlx,llamacpp}_{midstream,after}_pxplus-vga8x16.png.

### 9.4 Rename Qwen3-4B -> Qwen3.5-4B (approval S3-RENAME-QWEN35)
* The default 16 GB model is now id mlx-community/Qwen3.5-4B-MLX-4bit, short "Qwen3.5-4B", so the chat prefix is "Qwen3.5>".
  The full name in the CHAT title and transcript is Qwen3.5-4B-MLX-4bit. This applies in all 3 themes, full and basic, load and idle.
* The approval is 8 [[change]] entries, one per row, because the approvals format has one region per entry. Each has id S3-RENAME-QWEN35,
  reason "David approved rename Dec 16 5:48 PM ET (...)" and date 2026-12-16, and lists all 12 locked names.
  Rows are 0-based: row 0 cols 18-63; row 3 cols 15-29; row 5 cols 24-56; row 11 cols 7-77; row 12 cols 9-56; row 13 cols 7-31; row 25 cols 7-71; row 26 cols 9-40.
* Changed cells against the previous lock: **319 in each of the 12 locked files**, all inside those regions. The lock gate passed with only those cells.
  No other diff was found. The 319 includes cells that shifted because of the 2-character longer name and prefix (the SIM pill and the line continuations).
* Then re-locked. The previous lock is kept in golden/s2_locked_prev_s3rename/. The approval entries now carry relocked = "2026-12-16", so they are a record
  and no longer whitelist anything; any future diff fails the gate again.
* New sha256 (golden/s2_locked/MANIFEST.sha256, shasum -c 24/24 OK):

| File | sha256 |
|---|---|
| idle_node01_fault_128x40_basic.styles.txt | 605faccb881e3729d54ef3e3eb786b64111e4dc259248c95f9c32603ec2a4ebf |
| idle_node01_fault_128x40_basic.txt | 4b86ea823ab6f71ebd505328c2563f37a1eda2b0c089eafab6cc184c24446c87 |
| idle_node01_fault_128x40.styles.txt | 605faccb881e3729d54ef3e3eb786b64111e4dc259248c95f9c32603ec2a4ebf |
| idle_node01_fault_128x40.txt | 4b86ea823ab6f71ebd505328c2563f37a1eda2b0c089eafab6cc184c24446c87 |
| idle_node01_huddy_128x40_basic.styles.txt | d428c2ae3fe15e7bfe5037087a20a11c8552be5c474f5be8607aca18bc37c360 |
| idle_node01_huddy_128x40_basic.txt | 4b86ea823ab6f71ebd505328c2563f37a1eda2b0c089eafab6cc184c24446c87 |
| idle_node01_huddy_128x40.styles.txt | d428c2ae3fe15e7bfe5037087a20a11c8552be5c474f5be8607aca18bc37c360 |
| idle_node01_huddy_128x40.txt | 4b86ea823ab6f71ebd505328c2563f37a1eda2b0c089eafab6cc184c24446c87 |
| idle_node01_matrix_128x40_basic.styles.txt | e47490dba0dfaa89b0aa7811364da204213346133b3fdb5af0f72415ba794340 |
| idle_node01_matrix_128x40_basic.txt | 4b86ea823ab6f71ebd505328c2563f37a1eda2b0c089eafab6cc184c24446c87 |
| idle_node01_matrix_128x40.styles.txt | e47490dba0dfaa89b0aa7811364da204213346133b3fdb5af0f72415ba794340 |
| idle_node01_matrix_128x40.txt | 4b86ea823ab6f71ebd505328c2563f37a1eda2b0c089eafab6cc184c24446c87 |
| node01_fault_128x40_basic.styles.txt | e59014c65ea7d9241483632377f36d43cbc0846ae9a6fb846f21586053da1b53 |
| node01_fault_128x40_basic.txt | adba690804a69931d85ad6364581abe5c4d5dac8d6102b5a7bccbd15427da963 |
| node01_fault_128x40.styles.txt | e59014c65ea7d9241483632377f36d43cbc0846ae9a6fb846f21586053da1b53 |
| node01_fault_128x40.txt | adba690804a69931d85ad6364581abe5c4d5dac8d6102b5a7bccbd15427da963 |
| node01_huddy_128x40_basic.styles.txt | e41ad7bb7e2434bbd83d2bcc34d875ad42d56ce1413e0e0295c08da327232635 |
| node01_huddy_128x40_basic.txt | adba690804a69931d85ad6364581abe5c4d5dac8d6102b5a7bccbd15427da963 |
| node01_huddy_128x40.styles.txt | e41ad7bb7e2434bbd83d2bcc34d875ad42d56ce1413e0e0295c08da327232635 |
| node01_huddy_128x40.txt | adba690804a69931d85ad6364581abe5c4d5dac8d6102b5a7bccbd15427da963 |
| node01_matrix_128x40_basic.styles.txt | d0c1f2121bd27cab55b55a53735d2169df8c36de4b5ad18459b2a1ab69fd984a |
| node01_matrix_128x40_basic.txt | adba690804a69931d85ad6364581abe5c4d5dac8d6102b5a7bccbd15427da963 |
| node01_matrix_128x40.styles.txt | d0c1f2121bd27cab55b55a53735d2169df8c36de4b5ad18459b2a1ab69fd984a |
| node01_matrix_128x40.txt | adba690804a69931d85ad6364581abe5c4d5dac8d6102b5a7bccbd15427da963 |

* Fixes (a), (b) and the other S3 changes did not change any locked 128x40 cell. After the re-lock the per-file diff is 0 for all 12 files
  (golden/verify/s3/final_lockdiff.json).

### 9.5 Final verification (job j20261216-191044-1c274e, 19:10:44-19:10:55 EST)
build=0, test=0, tests_ok=71, lock_gate=0 (4/4), clippy -D warnings=0, clippy plain=0, renders=0. Manifest 24/24 OK. No engine servers left running.

### 9.6 Leftovers
* The MTP numbers are contended (plain slot). No --whole run was possible.
* GEN tok and TURNS in INFERENCE update only when the stream ends; the live tok/s updates during the stream.
* WTS/KV memory split is still not reported by the engines ("WTS --G").
* The golden 128x40 fixtures still label KV "36L FP16 (MLX)", the old Qwen3-4B layer count. This was not changed, since it would touch the locked render.
* Ports stay 18430/18431/18432. Strata stays off and is refused on BotMachine (Ram(16, 24)).

## 10. S3 correctness and polish audit (HOLD S4; approved 7:16 PM and 7:17 PM ET, 2026-12-16)

David's instruction (via Brainstorm, 7:17 PM ET): "Fix everything and anything. Let's make it superb!" S4 has not started.

### 10.1 Audit scope
F1 HUD, F2 APPS, F3 sysmon and /help, in 3 themes (huddy, matrix, fault), at 128x40, 128x44 and 128x52, in the idle, load, SIM and no-engine states, plus MLX and llama.cpp mid-stream and after-stream. The before set was captured first.
- Before: golden/png/s3_polish/before/ (175 files), copied to /workspace/swarmhud/renders/s3_polish/before/
- After: golden/png/s3_polish/after/ (179 files, including 4 *_kvfix_* copies), copied to /workspace/swarmhud/renders/s3_polish/after/
- kvfix renders: /workspace/swarmhud/renders/s3/node01_huddy_128x40_tui_{mlx,llamacpp}_after_kvfix_pxplus-vga8x16.png

### 10.2 Fixes
Locked cells (logged in golden/approved_changes.toml, both now relocked = "2026-12-16"):
- S3-KV-LABEL: RING-0 RUNTIME KV row (row 35, cols 89-102). It is now built from the live engine's model files: layer count from config.json (MLX) or GGUF block_count minus nextn_predict_layers (llama.cpp), KV layer count from layer_types, and the KV type actually in use (MLX dtype or --kv-bits; llama.cpp -ctk/-ctv from argv, default f16). SIM shows "-- (SIM)". 14 cells per locked view.
- S3-POLISH-1: INFERENCE TOKS KV type (row 29, cols 103-110). It was a hardcoded "(FP16 KV)"; it now shows the running KV type, or "--". 8 cells per locked view.
- Total: 22 cells per locked view x 12 views (24 files: text plus style) = 264 cells. The pre-relock gate passed with diffs only in these cells.

Unlocked (live, engine or non-golden) fixes:
- WTS --G now shows the real weights size on disk (MLX: safetensors sum, 2.8G; llama.cpp: GGUF size, 2.5G).
- GEN and TURNS update live while streaming (TURNS +1 on the first token, GEN per piece, and reverted on error).
- ctx window: MLX 262144 native (or --max-kv-size); llama.cpp n_ctx from /props (8192). KV bar, CTX and UPTM NATIVE now use real values; with no runtime they show "--".
- Chat title model name comes from the live engine (e.g. Qwen3.5-4B-MLX-4bit, Qwen3.5-4B-IQ4_XS).
- llama.cpp layer count: 33L (MTP head counted) fixed to 32L.
- System prompt v3: at most three short sentences, plain punctuation, no repetition. This removed the "text-based UI terminal interface" redundancy and the em dashes.
- Model reply text is passed through font_safe (characters outside the PxPlus VGA coverage are mapped to ASCII).
- F2 hint was truncated; it is now "TAB:Focus  1/Enter:Run  ESC:Chat". Enter and 1 on F2 now launch the app (F3).
- F3 body read "not active in S1"; it now reads "sandboxed app slot: not active yet (S6)".
- No-engine chat message now says how to start an engine (--engine mlx or --engine llamacpp).

### 10.3 Skipped (needs colour, token or layout approval; for Brainstorm)
- F2 "READY" (green) and F3 "[LIVE]" (green) for an app slot that is not active yet: propose a muted "OFF"/"S6" (colour change).
- Footer "F2:Apps F3:App" vs top bar "F3:sysmon" (S1 replica text in locked row 39).
- F2 title "[1-9 / Enter]" while only app 1 exists (locked S1 text).
- No-engine view still shows the default model name in the chat title (S1/S2 golden text).

### 10.4 Engine answers ("What is a SwarmHUD node?", prompt v3)
- MLX (Qwen3.5-4B-MLX-4bit, KV row "32L (8 KV) BF16 (MLX)", TOKS 251 / 262144 (BF16 KV), GEN 56, peak 20.9 tok/s): "A SwarmHUD node is a single Apple Silicon Mac within the swarm that runs a local AI model. Each node assumes one specific role, such as Doctor, Witness, or Owner, to manage fault diagnosis and repair. All operations occur locally on the device without any cloud connection."
- llama.cpp (Qwen3.5-4B-IQ4_XS, -ctk/-ctv q4_0, -c 8192; KV row "32L (8 KV) Q4_0 (LLAMA.CPP)", TOKS 262 / 8192 (Q4_0 KV), GEN 67, peak 19.5 tok/s): "A SwarmHUD node is a single Apple Silicon Mac within the swarm that runs a local model to diagnose faults or verify fixes. It operates in one of three roles: Doctor, Witness, or Owner, and communicates securely via Thunderbolt Bridge, Ethernet, or Wi-Fi. All operations occur locally on the Mac without any cloud involvement."

### 10.5 PTY click-through (tools/s3_pty_clickthrough.sh)
pass=45, fail=0, 29 captures. It covered F1/F2/TAB/1/Enter/ESC/Ctrl+W/F3, F5/F6/F7, Ctrl+T theme cycle and back, /help /effort /tools (x2) /net /bogus, chat with no engine, /clear /reset /apps, Ctrl+L, resize 40->44->52->40, and Ctrl+C quit, with no stray process.

### 10.6 Re-lock and verification
- Backup: golden/s2_locked_prev_s3polish/. Re-lock manifest: shasum -c 24/24 OK.
- Final tools/s2_verify.sh (19:49:08 EST): build=0 test=0 tests_ok=83 lock_gate=0 (4/4, 0 unapproved diffs) clippy=0 clippy_plain=0 renders=0. PxPlus coverage: missing none.
- No engine or swarmhud processes left.
- Logs: golden/verify/s3_polish/.

## 11. S3-POLISH-2..5 (David approved at 7:52 PM ET, 2026-12-16)

| Id | Change | Locked cells |
|---|---|---|
| S3-POLISH-2 | Inactive S6 app slot: F2 shows the app as muted "OFF" (theme muted token, no new colour) instead of green "READY"; F3 header shows muted "[OFF]" instead of green "[LIVE]". Driven by ViewModel.app_active (false until S6). | 0 (F2/F3 are not in the locked set) |
| S3-POLISH-3 | Footer F3 label is built from the open app name, matching the top bar tab: "F3:sysmon" (was "F3:App"). /help "F3 App" is now "F3 sysmon" too. | 16 per locked file (row 39, cols 39-54), 12 files, 192 total |
| S3-POLISH-4 | F2 title from the real app count: "[1 / Enter]" for one app (was "[1-9 / Enter]"); "[1-N / Enter]" for N; "[no apps]" for 0. | 0 |
| S3-POLISH-5 | No engine: chat title model is "--" (was the RAM-tier default model name). Live engine: model read from its files. SIM: the labelled SIM model, unchanged. | 0 (locked renders use the SIM runtime) |

What F3 shows: the F3 tab is the open-app page. The top bar label is `F3:{app_name}`. The page header is "APP :: sysmon" and the card title is "sysmon". sysmon is the only installed app, and its slot body reads "sandboxed app slot: not active yet (S6)". So "F3:sysmon" names what F3 shows, while "[OFF]" states truthfully that the slot isn't running yet.

Entries S3-POLISH-2, -4 and -5 are records only. They were marked relocked from the start, so the gate never whitelisted any cell for them.

Gate before the re-lock: 4/4 passed, with diffs only in S3-POLISH-3's region. Comparing the new lock with golden/s2_locked_prev_s3polish2/ gives exactly 16 cells per file in row 39, cols 39-54 (golden/verify/s3_polish2/lockdiff_relock.txt).

Re-lock: backup in golden/s2_locked_prev_s3polish2/. 13 entries are now relocked = "2026-12-16". shasum -c: 24/24 OK.

Verification (job j20261216-195732-9a9174, s2_verify finished 20:02:58 EST): build=0, test=0, tests_ok=87 (4 new in crates/app/tests/polish2.rs), lock_gate=0 (4/4), clippy=0, clippy_plain=0, renders=0, PxPlus coverage missing none. The PTY click-through passed 45 of 45 with 0 failures (29 steps). No processes were left.

Renders: golden/png/s3_polish2/before/ and after/ (175 each), copied to /workspace/swarmhud/renders/s3_polish2/{before,after}/.
- POLISH-2 and -4 (F2): {load,idle,sim,noengine}_{huddy,matrix,fault}_128x{40,44,52}_f2_pxplus-vga8x16.png
- POLISH-2 (F3): *_f3_pxplus-vga8x16.png
- POLISH-3 (footer): *_f1_pxplus-vga8x16.png and dump_*.png
- POLISH-5: noengine_*_f1_pxplus-vga8x16.png and dump_noengine_*.png
