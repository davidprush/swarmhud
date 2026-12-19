#!/bin/bash
# READ-ONLY cross-check of SwarmHUD telemetry against sudo powermetrics (gpu_power + thermal samplers).
# Writes no files: both streams are merged through a pipe and a comparison table is printed.
# Run on BotMachine as user david (it asks for the sudo password once, for powermetrics only):
#   bash /Users/Shared/GrokProjects/swarmhud/tools/pm_compare.sh 10 --load
# Args: N samples at 1 s (default 10); --load runs a short MLX matmul load (project venv) so the GPU is busy.
set -u
D=/Users/Shared/GrokProjects/swarmhud
N=10; [ $# -ge 1 ] && N=$1
LOAD=; [ $# -ge 2 ] && LOAD=$2
PY="$D/tools/venv/bin/python3"
sudo -v || exit 1
LP=
if [ "$LOAD" = "--load" ]; then
  "$PY" -c "import mlx.core as mx,time
a=mx.random.normal((2048,2048)); t=time.time()
while time.time()-t<$N+4: mx.eval(a@a)" & LP=$!
  sleep 2
fi
{ sudo /usr/bin/powermetrics --samplers gpu_power,thermal -i 1000 -n "$N" 2>&1 | sed -l 's/^/PM /' &
  "$D/target/release/swarmhud" --dump-telemetry "$N" | sed -l 's/^/SH /'
  wait; } | "$PY" "$D/tools/pm_compare.py" "$LOAD"
[ -n "$LP" ] && kill "$LP" 2>/dev/null
exit 0
