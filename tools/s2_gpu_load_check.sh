#!/bin/bash
# S2: drive the GPU for ~20 s with an MLX matmul loop and sample GPU readings once per second
# (SwarmHUD probe, ioreg IOAccelerator, macmon). Run through bm-gate (normal slot).
set -u
cd "$(dirname "$0")/.."
PROBE=target/release/examples/probe
MACMON=/opt/homebrew/Cellar/macmon/0.11.0/bin/macmon
PY=tools/venv/bin/python3
$PY -c "import mlx.core" 2>/dev/null || /opt/homebrew/bin/uv pip install --python $PY mlx >/dev/null 2>&1
$PY -c "import mlx.core as mx; print('mlx', mx.__version__, mx.default_device())"
sample() {
  local tag=$1
  local hid=$($PROBE | grep -E "sensor hid (GPU|SOC MTR|PMGR SOC)" | awk '{n=$NF; $1=$2=""; $NF=""; gsub(/^ +| +$/,""); printf "%s=%s;", $0, n}')
  local snap=$($PROBE | grep -E "^(gpu_busy_pct|gpu_temp_c)=" | tr '\n' ' ')
  local io=$(ioreg -r -d 1 -c IOAccelerator | grep -o '"Device Utilization %"=[0-9]*' | head -1)
  local mm=$(timeout 4 $MACMON pipe -s 1 -i 500 2>/dev/null | $PY -c "import sys,json; d=json.loads(sys.stdin.readline()); print('macmon_gpu_active=%.3f macmon_gpu_temp=%s' % (d['gpu_active_ratio'], d['temp']['gpu_temp_avg']))" 2>/dev/null)
  echo "$tag $(date +%H:%M:%S) $snap $io $mm | $hid"
}
for i in 1 2 3; do sample idle; done
$PY - <<'PY' &
import time, mlx.core as mx
a = mx.random.normal((2048, 2048)); b = mx.random.normal((2048, 2048))
t = time.time()
while time.time() - t < 22:
    c = a @ b
    mx.eval(c)
PY
LOAD=$!
sleep 2
for i in 1 2 3 4 5 6 7 8; do sample load; done
wait $LOAD
sleep 3
for i in 1 2 3; do sample after; done
