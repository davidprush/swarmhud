#!/usr/bin/env python3
"""Compare merged 'PM '-prefixed powermetrics text and 'SH '-prefixed swarmhud --dump-telemetry JSON (stdin).
Prints per-sample values, means and a verdict. Read-only; writes nothing."""
import json, re, sys, statistics as st, datetime as dt

pm, cur, sh = [], None, []
for raw in sys.stdin:
    if raw.startswith("SH "):
        try: sh.append(json.loads(raw[3:]))
        except ValueError: pass
        continue
    if not raw.startswith("PM "): continue
    l = raw[3:].strip()
    if l.startswith("*** Sampled system activity"):
        cur = {"when": l}; pm.append(cur); continue
    if cur is None: continue
    m = re.match(r"GPU (?:HW )?active residency:\s*([\d.]+)%", l)
    if m: cur["active"] = float(m.group(1))
    m = re.match(r"GPU (?:HW )?active frequency:\s*([\d.]+)\s*MHz", l)
    if m: cur["mhz"] = float(m.group(1))
    m = re.match(r"GPU idle residency:\s*([\d.]+)%", l)
    if m: cur["idle"] = float(m.group(1))
    m = re.match(r"GPU Power:\s*([\d.]+)\s*mW", l)
    if m: cur["mw"] = float(m.group(1))
    m = re.match(r"Current pressure level:\s*(\w+)", l)
    if m: cur["pressure"] = m.group(1)
LEV = {"Nominal": 0, "Moderate": 1, "Heavy": 2, "Trapping": 3, "Sleeping": 4}
for p in pm:
    if "active" not in p and "idle" in p: p["active"] = 100.0 - p["idle"]

def f(v, fmt): return (fmt % v) if isinstance(v, (int, float)) else "--"
mode = sys.argv[1] if len(sys.argv) > 1 and sys.argv[1] else "idle"
print("SwarmHUD vs sudo powermetrics (gpu_power,thermal), %s, mode: %s" % (dt.datetime.now().astimezone().strftime("%Y-%m-%d %H:%M:%S %Z"), mode))
row = "%-3s | %-9s %-7s %-8s %-9s | %-8s %-8s %-7s %-6s"
print(row % ("#", "pm_active", "pm_MHz", "pm_mW", "pm_therm", "sh_busy", "sh_temp", "sh_mem", "sh_th"))
for k in range(max(len(pm), len(sh))):
    p = pm[k] if k < len(pm) else {}; s = sh[k] if k < len(sh) else {}
    mem = s.get("mem_used_bytes"); mem = mem / 2**30 if isinstance(mem, (int, float)) else None
    print(row % (k + 1, f(p.get("active"), "%.1f%%"), f(p.get("mhz"), "%.0f"), f(p.get("mw"), "%.0f"), p.get("pressure", "--"),
                 f(s.get("gpu_busy_pct"), "%.0f%%"), f(s.get("gpu_temp_c"), "%.1fC"), f(mem, "%.2fG"), f(s.get("thermal_level"), "%d")))
pa = [p["active"] for p in pm if "active" in p]
sb = [s["gpu_busy_pct"] for s in sh if isinstance(s.get("gpu_busy_pct"), (int, float))]
fails = []
if pa and sb:
    d = st.mean(sb) - st.mean(pa)
    print("GPU busy mean: swarmhud %.1f%% vs powermetrics active residency %.1f%% (diff %+.1f points, tolerance +-15)" % (st.mean(sb), st.mean(pa), d))
    if abs(d) > 15: fails.append("busy")
else:
    print("GPU busy: missing data (powermetrics samples %d, swarmhud samples %d)" % (len(pa), len(sb))); fails.append("busy-missing")
pl = [LEV.get(p.get("pressure")) for p in pm if p.get("pressure") in LEV]
sl = [s.get("thermal_level") for s in sh if s.get("thermal_level") is not None]
if pl and sl:
    ok = set(pl) == set(sl)
    print("Thermal pressure levels: swarmhud %s vs powermetrics %s -> %s" % (sorted(set(sl)), sorted(set(pl)), "match" if ok else "MISMATCH"))
    if not ok: fails.append("thermal")
else:
    print("Thermal pressure: missing data")
print("GPU temperature: powermetrics has no temperature sampler on Apple Silicon; swarmhud source:", next((s.get("gpu_temp_src") for s in sh if s.get("gpu_temp_src")), "--"))
print("RESULT", "PASS" if not fails else "CHECK", fails)
