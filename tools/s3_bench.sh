#!/bin/bash
# S3 MLX A/B benchmark. Not self-gating; run once through bm-gate (plain slot, nice):
#   /Users/grokbot/bin/bm-gate swarmhud-s3-bench -- nice -n 10 tools/s3_bench.sh
set -u
cd "$(dirname "$0")/.."
export HF_HOME="$(pwd)/models/hf" HF_HUB_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 TMPDIR="$(pwd)/tmp" TOKENIZERS_PARALLELISM=false
V=golden/verify/s3; mkdir -p "$V" tmp
PY=runtimes/mlx/venv/bin/python
DRAFT=mlx-community/Qwen3.5-0.8B-MLX-4bit
free_mb() { vm_stat | awk '/page size of/ {ps=$8} /Pages free/ {f=$3} /Pages inactive/ {i=$3} /Pages purgeable/ {p=$3} END {gsub("\\.","",f); gsub("\\.","",i); gsub("\\.","",p); print int((f+i+p)*ps/1048576)}'; }
{
date '+started %Y-%m-%d %H:%M:%S %Z'
echo "load: $(sysctl -n vm.loadavg)  free+inactive+purgeable MB: $(free_mb)  swap: $(sysctl -n vm.swapusage)"
$PY tools/s3_bench.py mlx-community/Qwen3.5-4B-MLX-4bit qwen35_4b "$V/bench_qwen35_4b.json" --draft $DRAFT --runs 3; echo "exit_4b=$?"
echo "cooldown 60 s"; sleep 60
fm=$(free_mb)
echo "load: $(sysctl -n vm.loadavg)  free+inactive+purgeable MB: $fm  swap: $(sysctl -n vm.swapusage)"
if [ "$fm" -lt 7500 ]; then echo "SKIP 9B: only $fm MB reclaimable (need 7500 so the 6 GB model does not push other jobs into swap)"; else
$PY tools/s3_bench.py mlx-community/Qwen3.5-9B-4bit qwen35_9b "$V/bench_qwen35_9b.json" --draft $DRAFT --runs 3; echo "exit_9b=$?"; fi
echo "cooldown 60 s"; sleep 60
GGUF=$(ls models/hf/hub/models--unsloth--Qwen3.5-4B-MTP-GGUF/snapshots/*/Qwen3.5-4B-IQ4_XS.gguf 2>/dev/null | head -1)
if [ -n "$GGUF" ]; then $PY tools/s3_llama_bench.py runtimes/llamacpp/llama-b13385/llama-server "$GGUF" "$V/bench_llamacpp_qwen35_4b_iq4xs.json" --runs 3; echo "exit_llama=$?"; else echo "SKIP llama.cpp: GGUF not downloaded"; fi
echo "load: $(sysctl -n vm.loadavg)  swap: $(sysctl -n vm.swapusage)"
date '+finished %Y-%m-%d %H:%M:%S %Z'
} 2>&1 | tee "$V/bench.log"
