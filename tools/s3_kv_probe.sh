#!/bin/bash
# S3 polish: what llama-server reports about the loaded model and its KV cache (props, slots, metrics, log lines).
set -u
cd "$(dirname "$0")/.."
GGUF=$(ls models/hf/hub/models--unsloth--Qwen3.5-4B-MTP-GGUF/snapshots/*/Qwen3.5-4B-IQ4_XS.gguf | head -1)
runtimes/llamacpp/llama-b13385/llama-server -m "$GGUF" --host 127.0.0.1 --port 18431 -ngl 99 -c 8192 -fa on -ctk q4_0 -ctv q4_0 --jinja --no-webui -np 1 > tmp/probe_kv_llama.log 2>&1 & SP=$!
for i in $(seq 1 120); do curl -sf -m 2 http://127.0.0.1:18431/health >/dev/null 2>&1 && break; sleep 1; done
echo "== /props"; curl -s http://127.0.0.1:18431/props | head -c 6000; echo
echo "== /slots"; curl -s http://127.0.0.1:18431/slots | head -c 3000; echo
echo "== /v1/models"; curl -s http://127.0.0.1:18431/v1/models | head -c 2000; echo
echo "== log"; grep -iE "kv|cache|type_k|type_v|block_count|n_layer|full_attention" tmp/probe_kv_llama.log | head -30
kill $SP; wait $SP 2>/dev/null
pgrep -fl "llama-server|mlx_lm" || echo none-left
