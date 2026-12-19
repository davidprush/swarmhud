#!/bin/bash
# S3 end-to-end: real engines behind the SwarmHUD runtime adapter, localhost only. Not self-gating; run once
# through bm-gate (plain slot, nice). Starts each server on 127.0.0.1, records its listening sockets, sends one
# chat through 'swarmhud --engine ... --engine-chat' (measured tok/s), renders the HUD with the live engine,
# stops the server. Then the token-exact prompt-cache benchmark for both MLX models.
set -u
cd "$(dirname "$0")/.."
export HF_HOME="$(pwd)/models/hf" HF_HUB_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 TMPDIR="$(pwd)/tmp" TOKENIZERS_PARALLELISM=false
V=golden/verify/s3; P=golden/png/s3; mkdir -p "$V" "$P" tmp
PY=runtimes/mlx/venv/bin/python; RPY=tools/venv/bin/python3
BIN=target/release/swarmhud
FONT_PX=third_party/fonts/oldschool-pc-font-pack/PxPlus_IBM_VGA_8x16.ttf
PROMPT="${E2E_PROMPT:-In two sentences: what does a SwarmHUD node do?}"
wait_up() { for i in $(seq 1 120); do curl -sf -m 2 "$1/v1/models" >/dev/null 2>&1 && return 0; sleep 1; done; return 1; }
{
date '+started %Y-%m-%d %H:%M:%S %Z'
echo "== MLX (mlx_lm.server, Qwen3.5-4B-MLX-4bit) on 127.0.0.1:18430"
$PY -m mlx_lm server --model mlx-community/Qwen3.5-4B-MLX-4bit --host 127.0.0.1 --port 18430 > "$V/e2e_mlx_server.log" 2>&1 & SP=$!
if wait_up http://127.0.0.1:18430; then
  echo "listening:"; lsof -nP -a -p $SP -iTCP -sTCP:LISTEN | tail -n +2
  $BIN --engine mlx --engine-chat "$PROMPT" --render "$P/node01_huddy_128x40_live_mlx.json"; echo "e2e_mlx=$?"
  $RPY tools/render_png.py "$P/node01_huddy_128x40_live_mlx.json" $FONT_PX 16 8 16 "$P/node01_huddy_128x40_live_mlx_pxplus-vga8x16.png" --baseline 12
else echo "e2e_mlx=server_failed"; tail -20 "$V/e2e_mlx_server.log"; fi
kill $SP 2>/dev/null; wait $SP 2>/dev/null; sleep 10
echo "== llama.cpp (llama-server b13385, Qwen3.5-4B IQ4_XS, q4_0 KV) on 127.0.0.1:18431"
GGUF=$(ls models/hf/hub/models--unsloth--Qwen3.5-4B-MTP-GGUF/snapshots/*/Qwen3.5-4B-IQ4_XS.gguf | head -1)
runtimes/llamacpp/llama-b13385/llama-server -m "$GGUF" --host 127.0.0.1 --port 18431 -ngl 99 -c 8192 -fa on -ctk q4_0 -ctv q4_0 --jinja --no-webui -np 1 > "$V/e2e_llama_server.log" 2>&1 & SP=$!
if wait_up http://127.0.0.1:18431; then
  echo "listening:"; lsof -nP -a -p $SP -iTCP -sTCP:LISTEN | tail -n +2
  $BIN --engine llamacpp --engine-chat "$PROMPT" --render "$P/node01_huddy_128x40_live_llamacpp.json"; echo "e2e_llama=$?"
  $RPY tools/render_png.py "$P/node01_huddy_128x40_live_llamacpp.json" $FONT_PX 16 8 16 "$P/node01_huddy_128x40_live_llamacpp_pxplus-vga8x16.png" --baseline 12
else echo "e2e_llama=server_failed"; tail -20 "$V/e2e_llama_server.log"; fi
kill $SP 2>/dev/null; wait $SP 2>/dev/null; sleep 10
echo "== Strata gate on this Mac"
SWARMHUD_STRATA=1 $BIN --engine strata --engine-chat "hi"; echo "e2e_strata_gate_exit=$?"
if [ "${SKIP_CACHE:-0}" != 1 ]; then
echo "== prompt cache (token-exact reuse)"
$PY tools/s3_cache_bench.py mlx-community/Qwen3.5-4B-MLX-4bit "$V/cache_qwen35_4b.json"; echo "cache_4b=$?"
sleep 20
$PY tools/s3_cache_bench.py mlx-community/Qwen3.5-9B-4bit "$V/cache_qwen35_9b.json"; echo "cache_9b=$?"
fi
date '+finished %Y-%m-%d %H:%M:%S %Z'
} 2>&1 | tee "$V/e2e${E2E_TAG:-}.log"
