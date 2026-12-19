#!/bin/bash
# Runs tools/s3_mtp_bench.py with the project's llama.cpp build and the Qwen3.5-4B IQ4_XS (MTP) GGUF.
# usage: tools/s3_mtp_bench.sh 4k|32k CONFIGS TAG   (not self-gating; run through bm-gate)
set -u
cd "$(dirname "$0")/.."
GGUF=$(ls models/hf/hub/models--unsloth--Qwen3.5-4B-MTP-GGUF/snapshots/*/Qwen3.5-4B-IQ4_XS.gguf | head -1)
mkdir -p golden/verify/s3
echo "uptime at start: $(uptime)"
tools/venv/bin/python3 tools/s3_mtp_bench.py runtimes/llamacpp/llama-b13385/llama-server "$GGUF" "golden/verify/s3/mtp_$1_$3.json" --size "$1" --configs "$2" --runs 3
rc=$?
echo "uptime at end: $(uptime)"
pgrep -fl llama-server || echo "no llama-server left"
exit $rc
