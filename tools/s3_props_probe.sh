#!/bin/bash
set -u
cd "$(dirname "$0")/.."
GGUF=$(ls models/hf/hub/models--unsloth--Qwen3.5-4B-MTP-GGUF/snapshots/*/Qwen3.5-4B-IQ4_XS.gguf | head -1)
runtimes/llamacpp/llama-b13385/llama-server -m "$GGUF" --host 127.0.0.1 --port 18431 -ngl 99 -c 8192 -fa on -ctk q4_0 -ctv q4_0 --jinja --no-webui -np 1 > tmp/probe_llama.log 2>&1 & SP=$!
for i in $(seq 1 120); do curl -sf -m 2 http://127.0.0.1:18431/health >/dev/null 2>&1 && break; sleep 1; done
echo "== /slots"; curl -s http://127.0.0.1:18431/slots | head -c 1500; echo
echo "== kv lines in log"; grep -iE "kv|cache type|type_k|type_v" tmp/probe_llama.log | head -12
kill $SP; wait $SP
pgrep -fl "llama-server|mlx_lm" || echo none-left
