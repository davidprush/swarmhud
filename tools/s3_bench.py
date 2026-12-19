#!/usr/bin/env python3
"""S3 MLX benchmark (one model per process). Real measurements only; nothing is estimated.
Usage: runtimes/mlx/venv/bin/python tools/s3_bench.py REPO LABEL OUT.json [--draft REPO] [--runs N]
Measures with mlx-lm stream_generate (greedy):
  - prompt tok/s, generation tok/s, peak memory (mlx), N runs after one warm-up
  - prompt caching: second-turn prefill time with a reused prompt cache vs a cold full prefill
  - speculative decoding with a draft model (num_draft_tokens 2 and 4), if the cache supports it
  - GPU temperature / busy / thermal pressure from 'swarmhud --dump-telemetry' sampled during the run
  - swap used before/after (sysctl vm.swapusage)
"""
import json, os, subprocess, sys, threading, time, statistics as st, traceback

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
args = sys.argv[1:]
repo, label, out = args[0], args[1], args[2]
draft = args[args.index("--draft") + 1] if "--draft" in args else None
runs = int(args[args.index("--runs") + 1]) if "--runs" in args else 3
GEN = 128

def swap_mb():
    s = subprocess.run(["sysctl", "-n", "vm.swapusage"], capture_output=True, text=True).stdout
    try: return float(s.split("used = ")[1].split("M")[0])
    except Exception: return None

class Telemetry:
    def __init__(self):
        self.samples = []; self.p = subprocess.Popen([os.path.join(ROOT, "target/release/swarmhud"), "--dump-telemetry", "100000"], stdout=subprocess.PIPE, text=True)
        self.t = threading.Thread(target=self.read, daemon=True); self.t.start()
    def read(self):
        for line in self.p.stdout:
            try: self.samples.append(json.loads(line))
            except ValueError: pass
    def mark(self): return len(self.samples)
    def window(self, a, b=None):
        w = self.samples[a:b]
        temps = [s["gpu_temp_c"] for s in w if s.get("gpu_temp_c") is not None]
        busy = [s["gpu_busy_pct"] for s in w if s.get("gpu_busy_pct") is not None]
        th = [s["thermal_level"] for s in w if s.get("thermal_level") is not None]
        return {"samples": len(w), "gpu_temp_max_c": max(temps) if temps else None, "gpu_temp_mean_c": round(st.mean(temps), 1) if temps else None,
                "gpu_busy_mean_pct": round(st.mean(busy), 1) if busy else None, "thermal_level_max": max(th) if th else None}
    def stop(self): self.p.terminate()

res = {"repo": repo, "label": label, "runs": runs, "gen_tokens": GEN, "started": time.strftime("%Y-%m-%d %H:%M:%S %Z"), "swap_mb_before": swap_mb()}
tel = Telemetry(); time.sleep(1.5)
res["idle_before"] = tel.window(0)
import mlx.core as mx
import mlx_lm, importlib.metadata as md
from mlx_lm import load, stream_generate
from mlx_lm.models.cache import make_prompt_cache, can_trim_prompt_cache
res["versions"] = {p: md.version(p) for p in ["mlx", "mlx-metal", "mlx-lm", "transformers"]}
t0 = time.perf_counter(); model, tok = load(repo); res["load_s"] = round(time.perf_counter() - t0, 2)
res["active_memory_after_load_gb"] = round(mx.get_active_memory() / 1e9, 3)

def chat(msgs):
    return tok.apply_chat_template(msgs, add_generation_prompt=True, tokenize=False, enable_thinking=False)

DOC = ("SwarmHUD is a terminal app for a small swarm of Macs. Each node runs a local model, reports telemetry, "
       "signs every message with HMAC, and can hot-swap a repaired component into an A/B slot after testing it. ") * 22
PROMPT = chat([{"role": "user", "content": DOC + "\nSummarise the text above in five bullet points."}])
res["prompt_tokens"] = len(tok.encode(PROMPT))

def run(prompt, **kw):
    last = None; text = []
    for r in stream_generate(model, tok, prompt, max_tokens=GEN, **kw):
        last = r; text.append(r.text)
    return last, "".join(text)

# Warm-up (not counted).
run(chat([{"role": "user", "content": "Say hello."}]))
mx.clear_cache(); mx.reset_peak_memory()
rows = []; a = tel.mark()
for i in range(runs):
    r, txt = run(PROMPT)
    rows.append({"prompt_tokens": r.prompt_tokens, "prompt_tps": round(r.prompt_tps, 2), "gen_tokens": r.generation_tokens,
                 "gen_tps": round(r.generation_tps, 2), "peak_memory_gb": round(r.peak_memory, 3)})
res["base_runs"] = rows
res["base_median"] = {k: st.median([x[k] for x in rows]) for k in ["prompt_tps", "gen_tps", "peak_memory_gb"]}
res["base_telemetry"] = tel.window(a)
res["sample_output"] = txt[:300]

# Prompt caching: turn 1 fills a cache; turn 2 sends only the new tokens.
try:
    q1 = [{"role": "user", "content": DOC + "\nWhat does a node report?"}]
    p1 = chat(q1)
    cache = make_prompt_cache(model)
    r1, a1 = run(p1, prompt_cache=cache)
    q2 = q1 + [{"role": "assistant", "content": a1}, {"role": "user", "content": "And how are messages protected?"}]
    full2 = chat(q2)
    ids_full = tok.encode(full2)
    ids_seen = tok.encode(p1) + tok.encode(a1)
    # Longest common prefix between what the cache holds and the full turn-2 prompt.
    n = 0
    for x, y in zip(ids_seen, ids_full):
        if x != y: break
        n += 1
    cached_ok = n == len(ids_seen)
    t = time.perf_counter(); rw, _ = run(ids_full[len(ids_seen):] if cached_ok else ids_full, prompt_cache=cache if cached_ok else make_prompt_cache(model)); warm_s = time.perf_counter() - t
    t = time.perf_counter(); rc, _ = run(ids_full, prompt_cache=make_prompt_cache(model)); cold_s = time.perf_counter() - t
    res["prompt_cache"] = {"turn2_prompt_tokens_full": len(ids_full), "reused_tokens": n if cached_ok else 0, "prefix_matched": cached_ok,
        "warm_prefill_tokens": rw.prompt_tokens, "warm_prefill_s": round(rw.prompt_tokens / rw.prompt_tps, 3), "cold_prefill_s": round(rc.prompt_tokens / rc.prompt_tps, 3),
        "warm_total_s": round(warm_s, 2), "cold_total_s": round(cold_s, 2), "trimmable": can_trim_prompt_cache(cache)}
except Exception as e:
    res["prompt_cache"] = {"error": repr(e), "trace": traceback.format_exc()[-800:]}

# Speculative decoding with a draft model.
if draft:
    try:
        dm, _ = load(draft)
        spec = {"draft": draft}
        for k in (2, 4):
            rs = []
            for i in range(runs):
                r, _ = run(PROMPT, draft_model=dm, num_draft_tokens=k)
                rs.append({"gen_tps": round(r.generation_tps, 2), "prompt_tps": round(r.prompt_tps, 2), "peak_memory_gb": round(r.peak_memory, 3)})
            spec[f"k{k}"] = {"runs": rs, "gen_tps_median": st.median([x["gen_tps"] for x in rs])}
        res["speculative"] = spec
    except Exception as e:
        res["speculative"] = {"draft": draft, "error": repr(e)}
res["mtp"] = "mlx-lm %s drops the checkpoint's mtp.* weights when loading qwen3_5 (models/qwen3_5.py sanitize); no MTP decode path" % res["versions"]["mlx-lm"]
res["swap_mb_after"] = swap_mb()
res["finished"] = time.strftime("%Y-%m-%d %H:%M:%S %Z")
tel.stop()
json.dump(res, open(out, "w"), indent=1)
print(json.dumps({k: res[k] for k in ["label", "load_s", "prompt_tokens", "base_median", "base_telemetry", "swap_mb_before", "swap_mb_after"]}))
print("prompt_cache", json.dumps(res.get("prompt_cache"))[:600])
print("speculative", json.dumps(res.get("speculative"))[:600])
