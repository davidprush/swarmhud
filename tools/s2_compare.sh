#!/bin/bash
# S2 telemetry check: SwarmHUD's readings vs sudoless references, idle rounds then GPU-load rounds.
# References (powermetrics needs sudo, which the S2 rules forbid):
#   GPU busy  : macmon gpu_active_ratio (IOReport residency, independent) and ioreg Device Utilization %
#   GPU temp  : macmon gpu_temp_avg (null on M1 / macOS 27) -> reported as "no reference"
#   memory    : vm_stat with the Activity Monitor formula (anonymous - purgeable + wired + compressor)
#   thermal   : notifyutil -g com.apple.system.thermalpressurelevel
#   cores/chip: system_profiler SPDisplaysDataType, sysctl
# GPU load = MLX 2048x2048 matmul loop. Does NOT gate itself; run through the gate once:
#   /Users/grokbot/bin/bm-gate swarmhud-s2-compare -- nice -n 10 tools/s2_compare.sh
set -u
cd "$(dirname "$0")/.."
OUT=golden/verify/s2/compare
mkdir -p "$OUT"
BIN=target/release/swarmhud
MACMON=/opt/homebrew/Cellar/macmon/0.11.0/bin/macmon
PY=tools/venv/bin/python3
ROUNDS=${ROUNDS:-6}
RAW="$OUT/raw.jsonl"; : > "$RAW"
system_profiler SPDisplaysDataType > "$OUT/system_profiler.txt" 2>&1
sysctl -n machdep.cpu.brand_string hw.memsize hw.pagesize > "$OUT/sysctl.txt"
sample() {
  local phase=$1
  local sh=$($BIN --telemetry-json)
  local io=$(ioreg -r -d 1 -c IOAccelerator | grep -o '"Device Utilization %"=[0-9]*' | head -1 | cut -d= -f2)
  local mm=$(timeout 5 $MACMON pipe -s 1 -i 500 2>/dev/null | head -1)
  local vm=$(vm_stat | tr -d '"' | tr '\n' '|')
  local th=$(notifyutil -g com.apple.system.thermalpressurelevel | awk '{print $2}')
  echo "{\"phase\":\"$phase\",\"t\":\"$(date +%H:%M:%S)\",\"swarmhud\":$sh,\"ioreg_util\":${io:-null},\"macmon\":${mm:-null},\"vm_stat\":\"$vm\",\"thermal\":${th:-null}}" >> "$RAW"
}
for i in $(seq 1 $ROUNDS); do sample idle; sleep 1; done
$PY - <<'PY' &
import time, mlx.core as mx
a = mx.random.normal((2048, 2048)); b = mx.random.normal((2048, 2048))
t = time.time()
while time.time() - t < 30:
    mx.eval(a @ b)
PY
LOAD=$!
sleep 3
for i in $(seq 1 $ROUNDS); do sample load; sleep 1; done
wait $LOAD
$PY - "$RAW" "$OUT" <<'PY' | tee "$OUT/report.txt"
import json, re, sys
raw, out = sys.argv[1], sys.argv[2]
rows = [json.loads(l) for l in open(raw)]
sp = open(out + "/system_profiler.txt").read()
cores_ref = int(re.search(r"Total Number of Cores:\s*(\d+)", sp).group(1)) if "Total Number of Cores" in sp else None
chip_ref = re.search(r"Chipset Model:\s*(.+)", sp).group(1).strip() if "Chipset Model" in sp else None
memsize = int(open(out + "/sysctl.txt").read().split()[-2])
def vm_used(text):
    d = {}
    for part in text.split("|"):
        m = re.match(r"\s*(.+?):\s+(\d+)\.", part)
        if m: d[m.group(1)] = int(m.group(2))
    page = int(re.search(r"page size of (\d+) bytes", text).group(1))
    return (d["Anonymous pages"] - d["Pages purgeable"] + d["Pages wired down"] + d["Pages occupied by compressor"]) * page
fails = []
print("phase    time      busy  ioreg  macmon%  | mem_used_GB sw / vm_stat / macmon | temp_sw  macmon_temp | thermal sw/ref")
for r in rows:
    s, mm = r["swarmhud"], r["macmon"] or {}
    busy, io = s["gpu_busy_pct"], r["ioreg_util"]
    mmb = mm.get("gpu_active_ratio")
    mmb = None if mmb is None else 100 * mmb
    used_vm = vm_used(r["vm_stat"])
    used_mm = (mm.get("memory") or {}).get("ram_usage")
    tmm = (mm.get("temp") or {}).get("gpu_temp_avg")
    print(f"{r['phase']:<8} {r['t']}  {busy!s:>5} {io!s:>5} {('%.1f' % mmb) if mmb is not None else 'null':>7}  | "
          f"{s['mem_used_bytes']/2**30:6.2f} / {used_vm/2**30:6.2f} / {(used_mm or 0)/2**30:6.2f} | "
          f"{s['gpu_temp_c']!s:>7}  {tmm!s:>7} | {s['thermal_level']}/{r['thermal']}")
    if busy is None or mmb is None or abs(busy - mmb) > 15: fails.append(f"{r['t']} busy {busy} vs macmon {mmb}")
    if abs(s["mem_used_bytes"] - used_vm) > 0.02 * memsize: fails.append(f"{r['t']} mem {s['mem_used_bytes']} vs vm_stat {used_vm}")
    if s["thermal_level"] != r["thermal"]: fails.append(f"{r['t']} thermal {s['thermal_level']} vs {r['thermal']}")
    if tmm is not None and s["gpu_temp_c"] is not None and abs(s["gpu_temp_c"] - tmm) > 3: fails.append(f"{r['t']} temp {s['gpu_temp_c']} vs {tmm}")
s0 = rows[0]["swarmhud"]
print(f"cores: swarmhud {s0['gpu_cores']} / system_profiler {cores_ref}; chip: swarmhud {s0['chip']} / system_profiler {chip_ref}; mem_total {s0['mem_total_bytes']} / sysctl {memsize}")
if s0["gpu_cores"] != cores_ref: fails.append("cores")
if s0["mem_total_bytes"] != memsize: fails.append("mem_total")
idle = [r["swarmhud"]["gpu_temp_c"] for r in rows if r["phase"] == "idle"]
load = [r["swarmhud"]["gpu_temp_c"] for r in rows if r["phase"] == "load"]
nulls = all(((r["macmon"] or {}).get("temp") or {}).get("gpu_temp_avg") is None for r in rows)
print(f"gpu temp: no sudoless reference (macmon gpu_temp_avg null on all rounds: {nulls}); swarmhud idle {idle} -> load {load}")
print("tolerances: busy +-15 points vs macmon, memory +-2% of total vs vm_stat, thermal exact, cores exact, temp +-3C when a reference exists")
print("RESULT", "PASS" if not fails else "FAIL", fails)
PY
