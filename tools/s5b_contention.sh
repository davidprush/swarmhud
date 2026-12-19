#!/bin/bash
# S5b: N consecutive failover simulations under genuine CPU contention, each in its own preserved folder.
#   tools/s5b_contention.sh [N]     (default 20; called by tools/s5b_verify.sh)
# Not self-gating; run inside one plain bm-gate slot under nice -n 10. Contention runs inside the same job and at the
# same nice level as the simulations: 2 busy loops per logical CPU plus a looping from-scratch release build of
# transport + signing into tmp/s5b/contend_target. All of it is stopped (process groups) before the script exits.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
N=${1:-20}
STAMP=$(date +%Y%m%d-%H%M%S)
B="golden/verify/s5b/runs/$STAMP-$$"
OUT="golden/verify/s5b/contention_$N.txt"
SIMBIN=target/release/swarmhud-failover-sim
mkdir -p "$B" tmp/s5b
[ -x "$SIMBIN" ] || { echo "missing $SIMBIN (cargo build --release first)"; exit 2; }
set -m
PIDS=()
cleanup() {
  for p in "${PIDS[@]}"; do kill -TERM -- "-$p" 2>/dev/null; done
  sleep 1
  for p in "${PIDS[@]}"; do kill -KILL -- "-$p" 2>/dev/null; done
  wait 2>/dev/null
  rm -rf tmp/s5b/contend_target
}
trap cleanup EXIT INT TERM
NCPU=$(sysctl -n hw.ncpu 2>/dev/null || echo 8)
for i in $(seq 1 $((NCPU * 2))); do ( while :; do :; done ) & PIDS+=($!); done
( while :; do rm -rf tmp/s5b/contend_target; CARGO_TARGET_DIR=tmp/s5b/contend_target cargo build --release -p swarmhud-transport -p swarmhud-signing > /dev/null 2>&1; done ) & PIDS+=($!)
set +m
sleep 3
{
  echo "S5b contention batch: $N consecutive failover simulations"
  echo "batch folder: $B"
  echo "started $(date '+%Y-%m-%d %H:%M:%S %Z')"
  echo "contention: $((NCPU * 2)) busy loops (2 per logical CPU, hw.ncpu=$NCPU) + looping from-scratch cargo release build, same job, same nice"
  echo "load at start: $(sysctl -n vm.loadavg 2>/dev/null)"
} | tee "$OUT"
pass=0
for i in $(seq 1 "$N"); do
  R="$B/run-$(printf %02d "$i")"
  "$SIMBIN" run "$R/sim" > "$R.stdout.txt" 2>&1
  code=$?
  mkdir -p "$R"; mv "$R.stdout.txt" "$R/stdout.txt"
  echo "$code" > "$R/exit_code"
  echo "$(sysctl -n vm.loadavg 2>/dev/null)" > "$R/loadavg"
  head1=$(head -1 "$R/stdout.txt")
  failed=$(grep -c '^FAIL' "$R/stdout.txt")
  [ "$code" -eq 0 ] && [ "$failed" -eq 0 ] && pass=$((pass + 1)) && res=PASS || res=FAIL
  echo "run-$(printf %02d "$i") $res exit=$code failed_checks=$failed | $head1 | load $(cat "$R/loadavg") | $R" | tee -a "$OUT"
  grep '^FAIL' "$R/stdout.txt" | sed 's/^/    /' | tee -a "$OUT"
done
echo "load at end: $(sysctl -n vm.loadavg 2>/dev/null)" | tee -a "$OUT"
cleanup
trap - EXIT INT TERM
echo "PASS $pass/$N" | tee -a "$OUT"
tools/venv/bin/python3 - "$B" "$N" <<'PY' | tee -a "$OUT"
import sys, glob, os, statistics
b, n = sys.argv[1], int(sys.argv[2])
keys = ["failover_carrier_ms", "failover_silent_ms", "failback_ms", "recover_from_offline_ms"]
agg = {k: {"min": [], "median": [], "max": [], "n": 0} for k in keys}
sup = []
runs = sorted(glob.glob(os.path.join(b, "run-*")))
for r in runs:
    for line in open(os.path.join(r, "stdout.txt")):
        p = line.split()
        if len(p) >= 3 and p[0] == "TIMINGS" and p[1] in agg:
            kv = dict(x.split("=") for x in p[2:] if "=" in x)
            for f in ("min", "median", "max"): agg[p[1]][f].append(int(kv[f]))
            agg[p[1]]["n"] += int(kv["n"])
        if len(p) == 3 and p[0] == "TIMINGS" and p[1] == "flap_suppressed": sup.append(int(p[2]))
print("folders: %d of %d present: %s" % (sum(os.path.isfile(os.path.join(r, "sim", "summary.txt")) for r in runs), n, ", ".join(os.path.basename(r) for r in runs)))
print("TIMINGS ACROSS %d RUNS (min of run minimums / median of run medians / max of run maximums; samples = total measurements)" % len(runs))
for k in keys:
    a = agg[k]
    if a["min"]: print("  %-24s samples=%-4d min=%d median=%g max=%d" % (k, a["n"], min(a["min"]), statistics.median(a["median"]), max(a["max"])))
if sup: print("  %-24s per run min=%d median=%g max=%d" % ("flap_suppressed", min(sup), statistics.median(sup), max(sup)))
PY
left=$(pgrep -f "swarmhud-failover-sim|tmp/s5b/contend_target" | wc -l | tr -d ' ')
echo "processes_left=$left" | tee -a "$OUT"
echo "finished $(date '+%Y-%m-%d %H:%M:%S %Z')" | tee -a "$OUT"
[ "$pass" -eq "$N" ] && [ "$left" -eq 0 ]
