#!/usr/bin/env python3
"""S3 M1 benchmark: Qwen3.5-4B on MLX (mlx_lm.server, 127.0.0.1:18430) vs llama.cpp (llama-server, 127.0.0.1:18431).
Real measurements only. One engine at a time. Hard deadline: 37 min after start (then teardown, write, exit).
Writes golden/verify/s3_bench/progress.jsonl (append per case) and raw_results.json (rewritten per case).
usage: s3_bench_m1.py [--selftest]"""
import json, os, re, subprocess, sys, threading, time, signal, statistics as st, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "golden/verify/s3_bench"); os.makedirs(OUT, exist_ok=True)
T0 = time.time(); DEADLINE = T0 + 37 * 60; RESERVE = 75
HF = os.path.join(ROOT, "models/hf/hub")
MLX_ID = "mlx-community/Qwen3.5-4B-MLX-4bit"
MLX_SNAP = os.path.join(HF, "models--mlx-community--Qwen3.5-4B-MLX-4bit/snapshots/32f3e8ecf65426fc3306969496342d504bfa13f3")
GGUF = os.path.join(HF, "models--unsloth--Qwen3.5-4B-MTP-GGUF/snapshots/86835bf9949e4d14d6860f7910b1340ad4f271a9/Qwen3.5-4B-IQ4_XS.gguf")
LSRV = os.path.join(ROOT, "runtimes/llamacpp/llama-b13385/llama-server")
PY = os.path.join(ROOT, "runtimes/mlx/venv/bin/python")
ENV = dict(os.environ, HF_HOME=os.path.join(ROOT, "models/hf"), HF_HUB_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1",
           TMPDIR=os.path.join(ROOT, "tmp"), TOKENIZERS_PARALLELISM="false")
SEED = 42
def now(): return time.strftime("%Y-%m-%d %H:%M:%S %Z")
def left(): return DEADLINE - time.time()
def el(): return round(time.time() - T0, 1)

RES = {"meta": {}, "cases": [], "skipped": [], "server_starts": [], "sustained": {}, "events": []}
LOCK = threading.Lock()
def save():
    with LOCK:
        tmp = os.path.join(OUT, "raw_results.json.tmp")
        with open(tmp, "w") as f: json.dump(RES, f, indent=1)
        os.replace(tmp, os.path.join(OUT, "raw_results.json"))
def progress(kind, rec):
    with open(os.path.join(OUT, "progress.jsonl"), "a") as f:
        f.write(json.dumps({"t": now(), "elapsed_s": el(), "kind": kind, **rec}) + "\n")
    save()
def event(msg):
    RES["events"].append({"t": now(), "elapsed_s": el(), "msg": msg}); progress("event", {"msg": msg}); print(f"[{el():7.1f}s] {msg}", flush=True)

# ---------------- sampler ----------------
def sh(cmd, t=10):
    try: return subprocess.run(cmd, capture_output=True, text=True, timeout=t).stdout
    except Exception: return ""
def swap_mb():
    m = re.search(r"used = ([\d.]+)M", sh(["sysctl", "-n", "vm.swapusage"])); return float(m.group(1)) if m else None
def vm_used_mb():
    out = sh(["vm_stat"]); pg = 16384; v = {}
    for k, pat in (("wired", "Pages wired down"), ("active", "Pages active"), ("comp", "Pages occupied by compressor")):
        m = re.search(pat + r":\s+(\d+)", out); v[k] = int(m.group(1)) if m else 0
    return round((v["wired"] + v["active"] + v["comp"]) * pg / 1048576, 1), round(v["wired"] * pg / 1048576, 1)
def therm():
    out = sh(["pmset", "-g", "therm"]); lim = re.findall(r"(CPU_Speed_Limit|CPU_Scheduler_Limit|CPU_Available_CPUs)\s*=\s*(\d+)", out)
    if lim: return {k: int(v) for k, v in lim}
    return ("no thermal warning level recorded" if "No thermal warning" in out or "thermal warning level" in out.lower() else out.strip()[-160:])
class Sampler(threading.Thread):
    def __init__(s): super().__init__(daemon=True); s.pid = None; s.samples = []; s.stop = False
    def run(s):
        i = 0
        while not s.stop:
            pid = s.pid; rss = fp = None
            if pid:
                o = sh(["ps", "-o", "rss=", "-p", str(pid)]).strip(); rss = round(int(o) / 1024, 1) if o.isdigit() else None
                if i % 3 == 0:
                    m = re.search(r"Footprint:\s+([\d.]+)\s+(KB|MB|GB)", sh(["footprint", "-p", str(pid)], 8))
                    if m: fp = round(float(m.group(1)) * {"KB": 1 / 1024, "MB": 1, "GB": 1024}[m.group(2)], 1)
            used, wired = vm_used_mb()
            s.samples.append((time.time(), pid, rss, fp, used, wired, swap_mb())); i += 1
            time.sleep(1)
    def window(s, t0, t1, pid=None):
        w = [x for x in s.samples if t0 <= x[0] <= t1 + 1 and (pid is None or x[1] == pid)]
        mx = lambda j: max([x[j] for x in w if x[j] is not None], default=None)
        sw = [x[6] for x in w if x[6] is not None]
        return {"peak_rss_mb": mx(2), "peak_footprint_mb": mx(3), "peak_sys_used_mb": mx(4), "peak_wired_mb": mx(5),
                "swap_before_mb": sw[0] if sw else None, "swap_peak_mb": max(sw) if sw else None,
                "swap_delta_mb": round(max(sw) - sw[0], 2) if sw else None, "samples": len(w)}
SAMP = Sampler()

# ---------------- servers ----------------
SERVERS = []
def start_server(name, cmd, port, logname, ready_s=180):
    lf = open(os.path.join(OUT, logname), "a"); lf.write(f"\n=== {now()} {' '.join(cmd)}\n"); lf.flush()
    t = time.time(); p = subprocess.Popen(cmd, cwd=ROOT, env=ENV, stdout=lf, stderr=subprocess.STDOUT, start_new_session=True)
    SERVERS.append(p); SAMP.pid = p.pid; ok = False
    while time.time() - t < min(ready_s, max(5, left() - RESERVE)):
        if p.poll() is not None: break
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/v1/models", timeout=2) as r:
                if r.status == 200: ok = True; break
        except Exception: time.sleep(1)
    time.sleep(2)
    rec = {"engine": name, "cmd": cmd, "pid": p.pid, "ready": ok, "load_s": round(time.time() - t, 2), "exit": p.poll(),
           "mem": SAMP.window(t, time.time(), p.pid)}
    RES["server_starts"].append(rec); progress("server_start", rec)
    if not ok: stop_server(p)
    return p if ok else None
def stop_server(p):
    if p is None: return
    try: os.killpg(p.pid, signal.SIGTERM)
    except Exception: pass
    try: p.wait(15)
    except Exception:
        try: os.killpg(p.pid, signal.SIGKILL); p.wait(5)
        except Exception: pass
    SAMP.pid = None

# ---------------- requests ----------------
def chat(port, messages, max_tokens, think, timeout):
    body = {"model": MLX_ID if port == 18430 else "qwen", "messages": messages, "max_tokens": max_tokens, "temperature": 0.0,
            "seed": SEED, "stream": True, "stream_options": {"include_usage": True},
            "chat_template_kwargs": {"enable_thinking": bool(think)}}
    if port == 18431: body["cache_prompt"] = True
    req = urllib.request.Request(f"http://127.0.0.1:{port}/v1/chat/completions", data=json.dumps(body).encode(),
                                 headers={"Content-Type": "application/json"})
    ts = time.time(); tf = tl = None; content = []; reasoning = []; usage = timings = None; finish = None; nchunks = 0
    with urllib.request.urlopen(req, timeout=timeout) as r:
        for raw in r:
            line = raw.decode("utf-8", "replace").strip()
            if not line.startswith("data:"): continue
            data = line[5:].strip()
            if data == "[DONE]": break
            try: j = json.loads(data)
            except Exception: continue
            if j.get("usage"): usage = j["usage"]
            if j.get("timings"): timings = j["timings"]
            for ch in j.get("choices") or []:
                d = ch.get("delta") or {}
                c = d.get("content") or ""; rz = d.get("reasoning_content") or d.get("reasoning") or ""
                if c or rz:
                    t = time.time(); tf = tf or t; tl = t; nchunks += 1
                    if c: content.append(c)
                    if rz: reasoning.append(rz)
                if ch.get("finish_reason"): finish = ch["finish_reason"]
    te = time.time()
    u = usage or {}; pt = u.get("prompt_tokens"); ct = u.get("completion_tokens")
    cached = (u.get("prompt_tokens_details") or {}).get("cached_tokens")
    if timings and cached is None: cached = timings.get("cache_n")
    rec = {"wall_s": round(te - ts, 3), "ttft_s": round(tf - ts, 3) if tf else None, "prompt_tokens": pt, "completion_tokens": ct,
           "cached_tokens": cached, "finish": finish, "stream_chunks": nchunks,
           "content": "".join(content), "reasoning_chars": len("".join(reasoning))}
    evald = (pt - (cached or 0)) if pt is not None else None
    rec["prompt_tokens_evaluated"] = evald
    rec["client_prefill_tps"] = round(evald / (tf - ts), 2) if (tf and evald) else None
    rec["client_decode_tps"] = round((ct - 1) / (tl - tf), 2) if (tf and tl and ct and ct > 1 and tl > tf) else None
    if timings:
        rec["server_timings"] = {k: timings.get(k) for k in ("cache_n", "prompt_n", "prompt_ms", "prompt_per_second", "predicted_n",
                                                             "predicted_ms", "predicted_per_second", "draft_n", "draft_n_accepted")}
        rec["prefill_tps"] = round(timings.get("prompt_per_second") or 0, 2); rec["decode_tps"] = round(timings.get("predicted_per_second") or 0, 2)
        rec["timing_source"] = "llama-server timings (client wall-clock cross-check in client_*)"
    else:
        rec["prefill_tps"] = rec["client_prefill_tps"]; rec["decode_tps"] = rec["client_decode_tps"]
        rec["timing_source"] = "client stream: prefill=(prompt-cached)/TTFT, decode=(completion-1)/(t_last-t_first)"
    return rec

# ---------------- prompts ----------------
from tokenizers import Tokenizer
TOK = Tokenizer.from_file(os.path.join(MLX_SNAP, "tokenizer.json"))
def ntok(s): return len(TOK.encode(s, add_special_tokens=False).ids)
def section(i, salt):
    k = i * 7 + salt * 1009
    return (f"Section {i}: node {k % 7 + 1} ({['Doctor','Witness','Owner'][k % 3]}) reported GPU temperature {38 + (k * 37) % 41} C, "
            f"busy {(k * 53) % 100} %, {(k * 131) % 9000 + 500} MiB used, link {['TB','ETH','WIFI'][k % 3]}, "
            f"CRC32 {(k * 2654435761) % (1 << 32):08x}, HMAC ok, bank {'AB'[k % 2]} gen {k % 5}.\n")
ASK = "\n\nUsing the log above, name the section with the highest GPU temperature, then write a 120-word summary of the swarm's health."
PER = None
def doc(target, salt, ask=ASK):
    global PER
    PER = PER or ntok(section(1, 0)); budget = target - ntok(ask) - 40  # ~40 tokens of chat template
    n = max(1, budget // PER)
    text = "".join(section(i, salt) for i in range(1, n + 1)); k = ntok(text)
    while k < budget - PER: n += max(1, (budget - k) // PER); text = "".join(section(i, salt) for i in range(1, n + 1)); k = ntok(text)
    while k > budget and n > 1: n -= 1; text = "".join(section(i, salt) for i in range(1, n + 1)); k = ntok(text)
    return text + ask

NEEDLE_DOC = "".join(section(i, 77) for i in range(1, 25)) + "Note: the witness passphrase is TANGERINE-4417.\n" + "".join(section(i, 78) for i in range(25, 49))
EVAL = [
 ("tps_bar_fix", "This C function should return the percentage (0-100, floor) of x out of 2500, but returns 0 for most inputs:\n"
  "int main(int x) { return x / 2500 * 100; }\nReply with only the corrected one-line function."),
 ("mul", "What is 17 * 23? Reply with only the number."),
 ("word_math", "A node sends 3 signed messages per second for 2.5 minutes. How many messages does it send in total? Reply with only the number."),
 ("code_fix", "Fix the bug in this Python function so it returns the sum of the list. Reply with only the corrected code.\n"
  "def add_all(xs):\n    total = 0\n    for x in xs:\n        total = x\n    return total"),
 ("strict_json", "Return only a JSON object, with no code fences and no other text, with exactly these keys: \"node\" set to the integer 3, "
  "\"role\" set to the string \"Owner\", and \"ok\" set to true."),
 ("needle", NEEDLE_DOC + "\nWhat is the witness passphrase? Reply with only the passphrase."),
 ("sort", "Sort these numbers in ascending order: 42, 7, 19, 3, 25. Reply with only the numbers separated by commas."),
 ("count_r", "How many times does the letter r appear in the word strawberry? Reply with only the number."),
]
FENCE = "\x60\x60\x60"
def nows(s): return re.sub(r"\s+", "", s)
def strip_fence(s):
    s = s.strip(); m = re.match("^" + FENCE + r"[a-zA-Z]*\n(.*?)\n?" + FENCE + "$", s, re.S); return m.group(1) if m else s
def score(name, out):
    o = out.strip(); z = nows(o)
    if name == "tps_bar_fix":
        bad = "x/2500*100" in z
        good = any(p in z for p in ("x*100/2500", "(x*100)/2500", "100*x/2500", "(100*x)/2500", "returnx/25;", "x*100)/2500"))
        return good and not bad
    if name == "mul": return re.fullmatch(r"\D*391\D*", o) is not None
    if name == "word_math": return re.search(r"(?<!\d)450(?!\d)", o) is not None and len(re.findall(r"\d+", o)) <= 2
    if name == "code_fix":
        c = nows(strip_fence(o)); return ("total+=x" in c or "total=total+x" in c or "returnsum(xs)" in c)
    if name == "strict_json":
        try: return json.loads(o) == {"node": 3, "role": "Owner", "ok": True}
        except Exception: return False
    if name == "needle": return "TANGERINE-4417" in o
    if name == "sort": return z.strip(".") == "3,7,19,25,42"
    if name == "count_r": return re.fullmatch(r"\D*3\D*", o) is not None
    return False

# ---------------- cases ----------------
RATE = {}  # measured cold prefill / decode tok/s per engine
def run_case(engine, port, pid, name, messages, max_tokens, think, est_s, extra=None):
    if left() - RESERVE < est_s:
        rec = {"engine": engine, "case": name, "think": think, "reason": f"skipped: estimated {est_s:.0f}s > {left()-RESERVE:.0f}s left before the 37-min deadline reserve"}
        RES["skipped"].append(rec); progress("skip", rec); print("SKIP", rec, flush=True); return None
    t = time.time(); la = os.getloadavg(); sw0 = swap_mb()
    try: r = chat(port, messages, max_tokens, think, timeout=max(10, left() - RESERVE))
    except Exception as e: r = {"error": repr(e)[:300]}
    t1 = time.time()
    rec = {"engine": engine, "case": name, "think": think, "max_tokens": max_tokens, "start": time.strftime("%H:%M:%S", time.localtime(t)),
           "elapsed_s": el(), **r, "mem": SAMP.window(t, t1, pid), "swap_before_case_mb": sw0, "load_start": la, "load_end": os.getloadavg(),
           "therm": therm(), **(extra or {})}
    full = rec.get("content") or ""
    if len(full) > 600: rec["content"] = full[:600] + "...[cut]"
    RES["cases"].append(rec); progress("case", rec)
    print(f"[{el():7.1f}s] {engine} {name} think={think} pt={rec.get('prompt_tokens')} cached={rec.get('cached_tokens')} "
          f"prefill={rec.get('prefill_tps')} decode={rec.get('decode_tps')} ct={rec.get('completion_tokens')} rss={rec['mem']['peak_rss_mb']} "
          f"fp={rec['mem']['peak_footprint_mb']} swapd={rec['mem']['swap_delta_mb']} err={rec.get('error')}", flush=True)
    rec["_full"] = full
    return rec

def est(engine, n_eval, n_gen, warm=False):
    pf = 0 if warm else n_eval / RATE.get((engine, "pf"), 120.0); dc = n_gen / RATE.get((engine, "dc"), 10.0)
    return pf * 1.15 + dc + 5

def matrix(engine, port, pid):
    run_case(engine, port, pid, "warmup", [{"role": "user", "content": "Say OK."}], 8, False, 20)
    for size, target in (("4K", 4096), ("32K", 32768)):
        d_off = doc(target, salt=1 if size == "4K" else 3)
        r = run_case(engine, port, pid, f"ctx_{size}", [{"role": "user", "content": d_off}], 128, False, est(engine, target, 128),
                     {"ctx_label": size, "target_tokens": target, "cache_state": "cold"})
        if r and r.get("prefill_tps") and not r.get("error"):
            RATE[(engine, "pf")] = min(RATE.get((engine, "pf"), 1e9), r["prefill_tps"]); RATE[(engine, "dc")] = r["decode_tps"] or 10.0
            RATE[(engine, size)] = r["prefill_tps"]
        if size == "4K":  # thinking ON, cold (different document)
            run_case(engine, port, pid, f"ctx_{size}", [{"role": "user", "content": doc(target, salt=2)}], 256, True, est(engine, target, 256),
                     {"ctx_label": size, "target_tokens": target, "cache_state": "cold"})
        else:  # thinking ON, same document: prompt cache reuses the shared prefix (caching ON)
            run_case(engine, port, pid, f"ctx_{size}", [{"role": "user", "content": d_off}], 256, True, est(engine, 0, 256, True) + 30,
                     {"ctx_label": size, "target_tokens": target, "cache_state": "warm prefix (same document as thinking OFF)"})

def evals(engine, port, pid):
    for think, mt in ((False, 200), (True, 512)):
        for name, prompt in EVAL:
            r = run_case(engine, port, pid, f"eval_{name}", [{"role": "user", "content": prompt}], mt, think,
                         est(engine, ntok(prompt) + 30, mt), {"eval": name})
            if r is None: continue
            full = r.pop("_full", "")
            ok = score(name, full) if not r.get("error") else False
            r["eval_pass"] = ok; progress("eval_score", {"engine": engine, "eval": name, "think": think, "pass": ok,
                                                         "finish": r.get("finish"), "content": full[:200]})

def sustained(engine, port, pid, want_s=600):
    avail = left() - RESERVE - 20; dur = min(want_s, avail)
    if dur < 300:
        rec = {"engine": engine, "case": "sustained", "reason": f"skipped: only {avail:.0f}s left before the deadline reserve (need >= 300 s)"}
        RES["skipped"].append(rec); progress("skip", rec); print("SKIP", rec, flush=True); return
    event(f"{engine} sustained start, planned {dur:.0f}s"); t0 = time.time(); it = []; i = 0
    while time.time() - t0 < dur - 5 and left() > RESERVE + 10:
        i += 1; ta = time.time()
        try: r = chat(port, [{"role": "user", "content": doc(1024, salt=1000 + i)}], 256, False, timeout=max(10, min(300, left() - RESERVE)))
        except Exception as e: r = {"error": repr(e)[:200]}
        tb = time.time()
        rec = {"i": i, "t_rel_s": round(ta - t0, 1), "minute": int((ta - t0) // 60), "prefill_tps": r.get("prefill_tps"), "decode_tps": r.get("decode_tps"),
               "prompt_tokens": r.get("prompt_tokens"), "cached_tokens": r.get("cached_tokens"), "completion_tokens": r.get("completion_tokens"),
               "wall_s": r.get("wall_s"), "error": r.get("error"), "mem": SAMP.window(ta, tb, pid)}
        it.append(rec); progress("sustained_iter", {"engine": engine, **rec})
    t1 = time.time(); mins = {}
    for x in it:
        if x["prefill_tps"] and x["decode_tps"]: mins.setdefault(x["minute"], []).append(x)
    per = []
    for m in sorted(mins):
        xs = mins[m]; a = t0 + m * 60
        per.append({"minute": m + 1, "n": len(xs), "prefill_tps_median": round(st.median(x["prefill_tps"] for x in xs), 2),
                    "decode_tps_median": round(st.median(x["decode_tps"] for x in xs), 2), "mem": SAMP.window(a, a + 60, pid)})
    s = {"engine": engine, "planned_s": round(dur, 1), "actual_s": round(t1 - t0, 1), "iterations": len(it), "errors": sum(1 for x in it if x["error"]),
         "per_minute": per, "mem": SAMP.window(t0, t1, pid), "therm_end": therm(), "complete_10min": (t1 - t0) >= 590}
    if len(per) >= 2:
        f, l = per[0], per[-1]
        s["drift_decode_pct"] = round((l["decode_tps_median"] - f["decode_tps_median"]) / f["decode_tps_median"] * 100, 2)
        s["drift_prefill_pct"] = round((l["prefill_tps_median"] - f["prefill_tps_median"]) / f["prefill_tps_median"] * 100, 2)
    RES["sustained"][engine] = s; progress("sustained_summary", {k: v for k, v in s.items() if k != "per_minute"})
    event(f"{engine} sustained done: {len(it)} iters in {t1-t0:.0f}s, drift decode {s.get('drift_decode_pct')}%")

# ---------------- main ----------------
def deadline_guard():
    while True:
        time.sleep(1)
        if time.time() >= DEADLINE:
            try: event("HARD DEADLINE (37 min) reached: killing servers and exiting")
            except Exception: pass
            for p in SERVERS:
                try: os.killpg(p.pid, signal.SIGKILL)
                except Exception: pass
            RES["meta"]["deadline_hit"] = True; RES["meta"]["ended"] = now(); save(); os._exit(3)

def main():
    lv = subprocess.run([LSRV, "--version"], capture_output=True, text=True)
    RES["meta"] = {"started": now(), "deadline": time.strftime("%H:%M:%S %Z", time.localtime(DEADLINE)), "host": os.uname().nodename,
                   "gate": os.environ.get("BM_GATE_HELD_LEVEL", "?") + ":" + os.environ.get("BM_GATE_HELD", "?"), "seed": SEED,
                   "mlx_model": MLX_SNAP, "mlx_model_bytes": os.path.getsize(os.path.join(MLX_SNAP, "model.safetensors")),
                   "mlx_model_blob": os.path.basename(os.path.realpath(os.path.join(MLX_SNAP, "model.safetensors"))),
                   "gguf": GGUF, "gguf_bytes": os.path.getsize(GGUF), "gguf_blob": os.path.basename(os.path.realpath(GGUF)),
                   "llama_server_version": (lv.stdout + lv.stderr).strip()[-200:],
                   "mlx_versions": sh([PY, "-c", "import importlib.metadata as m;print({k:m.version(k) for k in ('mlx','mlx-lm','mlx-metal')})"]).strip(),
                   "swap_start_mb": swap_mb(), "load_start": os.getloadavg(), "therm_start": therm(),
                   "sysctl": sh(["sysctl", "-n", "hw.memsize", "machdep.cpu.brand_string"]).split("\n")[:2]}
    save(); SAMP.start(); threading.Thread(target=deadline_guard, daemon=True).start()
    event("MLX phase")
    p = start_server("mlx", [PY, "-m", "mlx_lm", "server", "--model", MLX_ID, "--host", "127.0.0.1", "--port", "18430"], 18430, "mlx_server.log")
    if p:
        matrix("mlx", 18430, p.pid); evals("mlx", 18430, p.pid); sustained("mlx", 18430, p.pid)
    stop_server(p); event("MLX stopped")
    time.sleep(3)
    event("llama.cpp phase"); lp = None
    for ctx in (262144, 131072, 65536, 33792):
        if left() - RESERVE < 120: break
        lp = start_server("llamacpp", [LSRV, "-m", GGUF, "--host", "127.0.0.1", "--port", "18431", "-ngl", "99", "-c", str(ctx), "-fa", "on",
                                       "-ctk", "q4_0", "-ctv", "q4_0", "--jinja", "--no-webui", "-np", "1"], 18431, "llama_server.log", 240)
        if lp: RES["meta"]["llama_ctx_allocated"] = ctx; event(f"llama-server up with -c {ctx}"); break
        event(f"llama-server failed to start with -c {ctx}")
    if lp:
        matrix("llamacpp", 18431, lp.pid); evals("llamacpp", 18431, lp.pid)
        if left() - RESERVE - 20 >= 600: sustained("llamacpp", 18431, lp.pid)
        else:
            RES["skipped"].append({"engine": "llamacpp", "case": "sustained", "reason": f"skipped: {left()-RESERVE:.0f}s left, a full 10-min run does not fit"})
            progress("skip", RES["skipped"][-1])
            rate = RATE.get(("llamacpp", "32K")); avail = left() - RESERVE - 60
            n = int((rate or 0) * avail * 0.6 // 8192 * 8192) if rate else 0
            n = min(n, RES["meta"].get("llama_ctx_allocated", 0) - 1024)
            if n > 32768:
                d = doc(n, salt=9)
                run_case("llamacpp", 18431, lp.pid, f"ctx_longest_{n//1024}K", [{"role": "user", "content": d}], 64, False, est("llamacpp", n, 64),
                         {"ctx_label": f"{n//1024}K", "target_tokens": n, "cache_state": "cold"})
            else:
                RES["skipped"].append({"engine": "llamacpp", "case": "ctx_longest_fill", "reason": f"skipped: at the measured 32K rate {rate} tok/s only ~{max(n,0)} tokens fit in the time left"})
                progress("skip", RES["skipped"][-1])
    stop_server(lp); event("llama.cpp stopped")
    if left() - RESERVE > 120:
        time.sleep(2)
        mp = start_server("llamacpp_mtp", [LSRV, "-m", GGUF, "--host", "127.0.0.1", "--port", "18431", "-ngl", "99", "-c", "8192", "-fa", "on",
                                           "-ctk", "q4_0", "-ctv", "q4_0", "--jinja", "--no-webui", "-np", "1", "--spec-type", "draft-mtp"], 18431, "llama_mtp_server.log", 120)
        if mp:
            run_case("llamacpp_mtp", 18431, mp.pid, "ctx_4K_spec_mtp", [{"role": "user", "content": doc(4096, salt=1)}], 128, False, 60,
                     {"ctx_label": "4K", "target_tokens": 4096, "cache_state": "cold", "optional": "spec-decode acceptance"})
        stop_server(mp)
    else:
        RES["skipped"].append({"engine": "llamacpp_mtp", "case": "spec_decode", "reason": "skipped: no time left"}); progress("skip", RES["skipped"][-1])

if __name__ == "__main__":
    if "--selftest" in sys.argv:
        for t in (1024, 4096, 32768): d = doc(t, 1); print(t, ntok(d))
        print("needle tokens", ntok(EVAL[5][1]))
        tests = {"tps_bar_fix": "int main(int x) { return x * 100 / 2500; }", "mul": "391", "word_math": "450",
                 "code_fix": FENCE + "python\ndef add_all(xs):\n    total = 0\n    for x in xs:\n        total += x\n    return total\n" + FENCE,
                 "strict_json": '{"node": 3, "role": "Owner", "ok": true}', "needle": "TANGERINE-4417", "sort": "3, 7, 19, 25, 42", "count_r": "3"}
        print({k: score(k, v) for k, v in tests.items()})
        print("neg", score("tps_bar_fix", "return x / 2500 * 100;"), score("strict_json", FENCE + "json\n{}\n" + FENCE), score("count_r", "2"), score("code_fix", "total = x"))
        print("therm", therm(), "swap", swap_mb(), "vm", vm_used_mb()); sys.exit(0)
    rc = 0
    try: main()
    except Exception as e: rc = 1; event(f"ERROR {e!r}")
    finally:
        for p in SERVERS: stop_server(p)
        SAMP.stop = True; RES["meta"]["ended"] = now(); RES["meta"]["total_s"] = el(); RES["meta"]["swap_end_mb"] = swap_mb(); save()
        print("DONE total_s", el(), flush=True)
    sys.exit(rc)
