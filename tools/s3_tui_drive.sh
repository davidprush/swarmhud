#!/bin/bash
# S3 fix (c): drive the interactive TUI chat in a headless PTY (tmux, socket inside the project), for one
# engine: start the local server, start 'swarmhud --engine KIND' at 128x40, type a prompt, capture the
# pane every 0.5 s while the reply streams and after it finishes, then stop everything.
# usage: tools/s3_tui_drive.sh mlx|llamacpp   (not self-gating; run through bm-gate)
set -u
cd "$(dirname "$0")/.."
KIND=$1
ROOTD=$(pwd)
export HF_HOME="$ROOTD/models/hf" HF_HUB_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 TMPDIR="$ROOTD/tmp" TOKENIZERS_PARALLELISM=false TMUX_TMPDIR="$ROOTD/tmp"
V=golden/verify/s3/tui_$KIND; P=golden/png/s3; mkdir -p "$V" "$P" tmp; rm -f "$V"/frame_*.ansi "$V"/frame_*.txt
SOCK="$ROOTD/tmp/tmux-s3.sock"; T="tmux -f /dev/null -S $SOCK"
PROMPT="What is a SwarmHUD node?"
if [ "$KIND" = mlx ]; then
  runtimes/mlx/venv/bin/python -m mlx_lm server --model mlx-community/Qwen3.5-4B-MLX-4bit --host 127.0.0.1 --port 18430 > "$V/server.log" 2>&1 & SP=$!; URL=http://127.0.0.1:18430
else
  GGUF=$(ls models/hf/hub/models--unsloth--Qwen3.5-4B-MTP-GGUF/snapshots/*/Qwen3.5-4B-IQ4_XS.gguf | head -1)
  runtimes/llamacpp/llama-b13385/llama-server -m "$GGUF" --host 127.0.0.1 --port 18431 -ngl 99 -c 8192 -fa on -ctk q4_0 -ctv q4_0 --jinja --no-webui -np 1 > "$V/server.log" 2>&1 & SP=$!; URL=http://127.0.0.1:18431
fi
cleanup() { $T kill-server 2>/dev/null; kill $SP 2>/dev/null; wait $SP 2>/dev/null; rm -f "$SOCK"; }
trap cleanup EXIT
for i in $(seq 1 180); do curl -sf -m 2 "$URL/v1/models" >/dev/null 2>&1 && break; sleep 1; done
echo "server up after ~${i}s; listening:"; lsof -nP -a -p $SP -iTCP -sTCP:LISTEN | tail -n +2
$T new-session -d -s shud -x 128 -y 40 "env TERM=xterm-256color TERM_PROGRAM=ghostty COLORTERM=truecolor $ROOTD/target/release/swarmhud --engine $KIND"
sleep 4
$T capture-pane -p -e -t shud > "$V/frame_000_before.ansi"; $T capture-pane -p -t shud > "$V/frame_000_before.txt"
$T send-keys -t shud -l "$PROMPT"; $T send-keys -t shud Enter
t0=$(date +%s)
n=1; idle_seen=0; busy_seen=0
while [ $(( $(date +%s) - t0 )) -lt 120 ]; do
  sleep 0.5
  f=$(printf "%03d" $n)
  $T capture-pane -p -e -t shud > "$V/frame_$f.ansi"; $T capture-pane -p -t shud > "$V/frame_$f.txt"
  if grep -q "INFERRING" "$V/frame_$f.txt"; then busy_seen=1; idle_seen=0; elif [ $busy_seen = 1 ]; then idle_seen=$((idle_seen+1)); fi
  n=$((n+1))
  [ $idle_seen -ge 8 ] && break
done
echo "frames=$n busy_seen=$busy_seen idle_frames_after=$idle_seen"
$T capture-pane -p -e -t shud > "$V/frame_999_after.ansi"; $T capture-pane -p -t shud > "$V/frame_999_after.txt"
tools/venv/bin/python3 tools/s3_tui_frames.py "$V" "$KIND" "$P"
