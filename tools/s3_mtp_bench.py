#!/usr/bin/env python3
"""S3 llama.cpp MTP on/off benchmark at long prompts (127.0.0.1 only, stdlib only, real measurements).
usage: s3_mtp_bench.py SERVER_BIN MODEL.gguf OUT.json --size 4k|32k --configs off_kv4,on_kv4[,off_f16,on_f16] [--runs 3]
Per config: start llama-server, 1 warm-up, then N runs with cache_prompt=false (full prefill every run).
Prefill and decode tok/s come from llama-server timings; end-to-end is the client wall time of the whole
request (send to last byte). Load averages (1/5/15 min) are recorded at the start and end of every run."""
import json, os, subprocess, sys, time, urllib.request, statistics as st

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
srv, gguf, out = sys.argv[1], sys.argv[2], sys.argv[3]
arg = lambda k, d: sys.argv[sys.argv.index(k) + 1] if k in sys.argv else d
size = arg("--size", "4k"); runs = int(arg("--runs", "3")); configs = arg("--configs", "off_kv4,on_kv4").split(",")
HOST, PORT = "127.0.0.1", 18431
BASE = f"http://{HOST}:{PORT}"
TARGET = {"4k": 4096, "32k": 32512}[size]
CTX = {"4k": 8192, "32k": 33792}[size]
KV4 = ["-ctk", "q4_0", "-ctv", "q4_0"]
MTP = ["--spec-type", "draft-mtp"]
FLAGS = {"off_kv4": KV4, "on_kv4": KV4 + MTP, "off_f16": [], "on_f16": MTP}
ASK = "\n\nFrom the log above, list the five sections with the highest GPU temperature, one line each: section number, node, temperature, and a one-sentence reason."

def post(path, body, timeout=3600):
    req = urllib.request.Request(BASE + path, data=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r: return json.loads(r.read())

def ready(p, t=240):
    t0 = time.time()
    while time.time() - t0 < t:
        if p.poll() is not None: return False
        try:
            with urllib.request.urlopen(BASE + "/health", timeout=2) as r:
                if r.status == 200: return True
        except Exception: time.sleep(1)
    return False

def section(i):
    return (f"Section {i}: node {i % 7 + 1} ({['Doctor','Witness','Owner'][i % 3]}) reported GPU temperature {38 + (i * 37) % 41} C, "
            f"busy {(i * 53) % 100} %, {(i * 131) % 9000 + 500} MiB used, link {['TB','ETH','WIFI'][i % 3]}, "
            f"CRC32 {(i * 2654435761) % (1 << 32):08x}, HMAC ok, bank {'AB'[i % 2]} gen {i % 5}.\n")

def ntok(text):
    return len(post("/tokenize", {"content": text})["tokens"])

def build_prompt():
    # Grow the log until the user message is TARGET tokens (measured with the server's own tokenizer).
    per = max(1, ntok(section(1)))
    n = max(1, (TARGET - ntok(ASK)) // per)
    while True:
        text = "".join(section(i) for i in range(1, n + 1)) + ASK
        k = ntok(text)
        if k >= TARGET - 8 or n > 100000: break
        n += max(1, (TARGET - k) // per)
    while k > TARGET and n > 1:
        n -= 1; text = "".join(section(i) for i in range(1, n + 1)) + ASK; k = ntok(text)
    return text, k

res = {"server": srv, "model": os.path.basename(gguf), "size": size, "target_tokens": TARGET, "ctx": CTX, "runs": runs,
       "slot": os.environ.get("BM_GATE_HELD_LEVEL", "?") + ":" + os.environ.get("BM_GATE_HELD", "?"),
       "started": time.strftime("%Y-%m-%d %H:%M:%S %Z"), "load_start": os.getloadavg(), "configs": {}}
prompt = None
for name in configs:
    log = open(os.path.join(ROOT, f"golden/verify/s3/mtp_{size}_{name}.log"), "w")
    cmd = [srv, "-m", gguf, "--host", HOST, "--port", str(PORT), "-ngl", "99", "-c", str(CTX), "-fa", "on", "--jinja", "--no-webui", "-np", "1"] + FLAGS[name]
    p = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
    r = {"flags": " ".join(FLAGS[name]) or "(f16 KV, no MTP)"}
    if not ready(p):
        log.close(); r["error"] = "server did not start: " + open(log.name).read()[-600:]
        p.kill(); res["configs"][name] = r; continue
    try:
        if prompt is None:
            prompt, k = build_prompt(); res["prompt_tokens_user_msg"] = k
        body = {"messages": [{"role": "user", "content": prompt}], "max_tokens": 128, "temperature": 0, "cache_prompt": False,
                "chat_template_kwargs": {"enable_thinking": False}}
        la0 = os.getloadavg(); t0 = time.time(); w = post("/v1/chat/completions", body).get("timings", {})
        r["warmup"] = {"prompt_n": w.get("prompt_n"), "e2e_s": round(time.time() - t0, 2), "load_start": la0, "load_end": os.getloadavg()}
        rows = []
        for i in range(runs):
            la0 = os.getloadavg(); t0 = time.time()
            j = post("/v1/chat/completions", body)
            e2e = time.time() - t0; la1 = os.getloadavg(); t = j.get("timings", {})
            rows.append({"prompt_n": t.get("prompt_n"), "prefill_tps": t.get("prompt_per_second"), "prefill_ms": t.get("prompt_ms"),
                         "gen_n": t.get("predicted_n"), "decode_tps": t.get("predicted_per_second"), "decode_ms": t.get("predicted_ms"),
                         "draft_n": t.get("draft_n"), "draft_accepted": t.get("draft_n_accepted"), "e2e_s": round(e2e, 3),
                         "load_start": [round(x, 2) for x in la0], "load_end": [round(x, 2) for x in la1]})
            print(name, i, json.dumps(rows[-1]), flush=True)
        r["runs"] = rows
        r["median"] = {k: round(st.median([x[k] for x in rows if x.get(k) is not None]), 3) for k in ["prefill_tps", "decode_tps", "e2e_s", "gen_n"]}
        acc = [(x["draft_accepted"], x["draft_n"]) for x in rows if x.get("draft_n")]
        if acc: r["draft_acceptance"] = round(sum(a for a, _ in acc) / max(1, sum(n for _, n in acc)), 3)
    except Exception as e:
        r["error"] = repr(e)
    p.terminate()
    try: p.wait(20)
    except Exception: p.kill()
    log.close()
    res["configs"][name] = r
    print(name, "median", json.dumps(r.get("median")), r.get("draft_acceptance"), r.get("error", ""), flush=True)
    time.sleep(5)
res["finished"] = time.strftime("%Y-%m-%d %H:%M:%S %Z"); res["load_end"] = os.getloadavg()
json.dump(res, open(out, "w"), indent=1)
