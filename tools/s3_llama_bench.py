#!/usr/bin/env python3
"""S3 llama.cpp benchmark through a local llama-server (127.0.0.1 only). Stdlib only. Real measurements.
Usage: python tools/s3_llama_bench.py SERVER_BIN MODEL.gguf OUT.json [--runs N]
Configs: base (f16 KV), kv4 (q4_0 K/V), mtp (--spec-type draft-mtp), mtp_kv4. Reads llama-server 'timings'."""
import json, os, subprocess, sys, time, threading, urllib.request, statistics as st, re

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
srv, gguf, out = sys.argv[1], sys.argv[2], sys.argv[3]
runs = int(sys.argv[sys.argv.index("--runs") + 1]) if "--runs" in sys.argv else 3
HOST, PORT = "127.0.0.1", 18431
BASE = f"http://{HOST}:{PORT}"
assert HOST in ("127.0.0.1", "localhost")
DOC = ("SwarmHUD is a terminal app for a small swarm of Macs. Each node runs a local model, reports telemetry, "
       "signs every message with HMAC, and can hot-swap a repaired component into an A/B slot after testing it. ") * 22
MSG = [{"role": "user", "content": DOC + "\nSummarise the text above in five bullet points."}]
CONFIGS = {
    "base": ["-fa", "on"],
    "kv4": ["-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0"],
    "mtp": ["-fa", "on", "--spec-type", "draft-mtp"],
    "mtp_kv4": ["-fa", "on", "-ctk", "q4_0", "-ctv", "q4_0", "--spec-type", "draft-mtp"],
}

def post(path, body, timeout=600):
    req = urllib.request.Request(BASE + path, data=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r: return json.loads(r.read())

def ready(p, t=180):
    t0 = time.time()
    while time.time() - t0 < t:
        if p.poll() is not None: return False
        try:
            with urllib.request.urlopen(BASE + "/health", timeout=2) as r:
                if r.status == 200: return True
        except Exception: time.sleep(1)
    return False

class Tel:
    def __init__(self): 
        self.s = []; self.p = subprocess.Popen([os.path.join(ROOT, "target/release/swarmhud"), "--dump-telemetry", "100000"], stdout=subprocess.PIPE, text=True)
        threading.Thread(target=lambda: [self.s.append(json.loads(l)) for l in self.p.stdout if l.startswith("{")], daemon=True).start()
    def win(self, a):
        w = self.s[a:]; t = [x["gpu_temp_c"] for x in w if x.get("gpu_temp_c") is not None]; b = [x["gpu_busy_pct"] for x in w if x.get("gpu_busy_pct") is not None]
        th = [x["thermal_level"] for x in w if x.get("thermal_level") is not None]
        return {"samples": len(w), "gpu_temp_max_c": max(t) if t else None, "gpu_busy_mean_pct": round(st.mean(b), 1) if b else None, "thermal_level_max": max(th) if th else None}

tel = Tel(); time.sleep(1.5)
res = {"server": srv, "model": gguf, "model_bytes": os.path.getsize(gguf), "runs": runs, "started": time.strftime("%Y-%m-%d %H:%M:%S %Z"), "configs": {}}
res["version"] = subprocess.run([srv, "--version"], capture_output=True, text=True).stderr.strip().splitlines()[:1]
for name, extra in CONFIGS.items():
    log = open(os.path.join(ROOT, f"golden/verify/s3/llama_{name}.log"), "w")
    cmd = [srv, "-m", gguf, "--host", HOST, "--port", str(PORT), "-ngl", "99", "-c", "8192", "--jinja", "--no-webui", "-np", "1"] + extra
    p = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
    r = {"cmd": " ".join(os.path.basename(c) if c in (srv, gguf) else c for c in cmd)}
    if not ready(p):
        log.close(); r["error"] = "server did not start; see log: " + open(log.name).read()[-600:]
        p.kill(); res["configs"][name] = r; continue
    peak_rss = [0]; stop = [False]
    def rss():
        while not stop[0]:
            o = subprocess.run(["ps", "-o", "rss=", "-p", str(p.pid)], capture_output=True, text=True).stdout.strip()
            if o: peak_rss[0] = max(peak_rss[0], int(o))
            time.sleep(0.5)
    threading.Thread(target=rss, daemon=True).start()
    body = {"messages": MSG, "max_tokens": 128, "temperature": 0, "cache_prompt": False, "chat_template_kwargs": {"enable_thinking": False}}
    try:
        post("/v1/chat/completions", dict(body, messages=[{"role": "user", "content": "Say hello."}], max_tokens=16))
        a = len(tel.s); rows = []
        for i in range(runs):
            j = post("/v1/chat/completions", body); t = j.get("timings", {})
            rows.append({k: t.get(k) for k in ["prompt_n", "prompt_per_second", "predicted_n", "predicted_per_second", "draft_n", "draft_n_accepted"]})
        r["runs"] = rows
        r["median"] = {k: st.median([x[k] for x in rows if x.get(k) is not None]) for k in ["prompt_per_second", "predicted_per_second"] if any(x.get(k) is not None for x in rows)}
        acc = [(x["draft_n_accepted"], x["draft_n"]) for x in rows if x.get("draft_n")]
        if acc: r["draft_acceptance"] = round(sum(a_ for a_, _ in acc) / sum(n for _, n in acc), 3)
        r["telemetry"] = tel.win(a)
        # Prompt caching: same prompt twice with cache_prompt=true; the second evaluates only new tokens.
        c1 = post("/v1/chat/completions", dict(body, cache_prompt=True)).get("timings", {})
        c2 = post("/v1/chat/completions", dict(body, cache_prompt=True)).get("timings", {})
        r["prompt_cache"] = {"first_prompt_n": c1.get("prompt_n"), "first_prompt_ms": c1.get("prompt_ms"), "second_prompt_n": c2.get("prompt_n"), "second_prompt_ms": c2.get("prompt_ms")}
    except Exception as e:
        r["error"] = repr(e)
    stop[0] = True; time.sleep(0.6)
    r["peak_rss_mib"] = round(peak_rss[0] / 1024, 1)
    p.terminate()
    try: p.wait(15)
    except Exception: p.kill()
    log.close()
    txt = open(log.name).read()
    r["buffers"] = re.findall(r"(?:model buffer size|KV buffer size|compute buffer size|MTP[^\n]{0,60}|spec[^\n]{0,0}draft[^\n]{0,80})\s*=?\s*[^\n]{0,40}", txt)[:12]
    res["configs"][name] = r
    print(name, json.dumps({k: r.get(k) for k in ["median", "draft_acceptance", "peak_rss_mib", "error", "prompt_cache"]})[:500], flush=True)
    time.sleep(20)
tel.p.terminate()
res["finished"] = time.strftime("%Y-%m-%d %H:%M:%S %Z")
json.dump(res, open(out, "w"), indent=1)
